//! Property tests and exhaustive checks for the app: the window's edges,
//! the waveform's scale, redraw skipping and settings written in place, then the
//! app driven through its public API as a person drives it (pointer paths, keys,
//! tabs, window sizes and time), each scene built headless on a fake clock. Seeds
//! are fixed; files live in temporary folders only.

use glint_app::chrome::{Edge, edge};
use glint_app::editor::level;
use glint_app::settings::{Known, set_cap};
use glint_core::presets::{DISCORD_CAPS, Presets};
use glint_core::schema::{load, to_text};
use proptest::prelude::*;
use proptest::test_runner::{Config as ProptestConfig, RngSeed};

fn config(cases: u32) -> ProptestConfig {
    ProptestConfig {
        cases,
        rng_seed: RngSeed::Fixed(0x6C69_6E74),
        failure_persistence: None,
        ..ProptestConfig::default()
    }
}

/// 684303b: Windows sizes the window from its outermost pixels. Every pixel within
/// `grip` of a side is on that side, every pixel within it of two is on their
/// corner, and every other pixel is on none; the outermost ring always is.
/// Exhaustive over every pixel of every window from 2 x 2 to 24 x 24 px at grips of
/// 1, 2, 4 and 8 px (about 390,000 cases).
#[test]
fn every_outermost_pixel_sizes_the_window() {
    for grip in [1u32, 2, 4, 8] {
        for w in 2u32..=24 {
            for h in 2u32..=24 {
                for x in 0..w {
                    for y in 0..h {
                        let (l, r) = (x < grip, x + grip >= w);
                        let (t, b) = (y < grip, y + grip >= h);
                        let got = edge(
                            f64::from(x),
                            f64::from(y),
                            f64::from(w),
                            f64::from(h),
                            f64::from(grip),
                        );
                        let side = |a: bool, b: bool| a || b;
                        assert_eq!(
                            got.is_some(),
                            side(l, r) || side(t, b),
                            "{w}x{h} grip {grip} at {x},{y}"
                        );
                        if x == 0 || y == 0 || x + 1 == w || y + 1 == h {
                            assert!(got.is_some(), "outermost {x},{y} of {w}x{h}");
                        }
                        let corner = matches!(
                            got,
                            Some(
                                Edge::TopLeft
                                    | Edge::TopRight
                                    | Edge::BottomLeft
                                    | Edge::BottomRight
                            )
                        );
                        assert_eq!(
                            corner,
                            side(l, r) && side(t, b),
                            "{w}x{h} grip {grip} at {x},{y}"
                        );
                    }
                }
            }
        }
    }
}

proptest! {
    #![proptest_config(config(1024))]

    /// 7187c81: the editor's waveform lanes are on a decibel scale. A lane's level
    /// stays in 0..=1, never falls as the sound grows, is full at full scale and
    /// empty at the floor, and halving the sound lowers it by exactly 6 dB of the
    /// lane while both stay inside it.
    #[test]
    fn a_waveform_lane_is_a_decibel_scale(
        a in 0.0f64..=1.0,
        b in 0.0f64..=1.0,
        floor in -96.0f64..-12.0,
    ) {
        let (lo, hi) = (a.min(b), a.max(b));
        let (x, y) = (level(lo, floor), level(hi, floor));
        prop_assert!((0.0..=1.0).contains(&x) && x <= y);
        prop_assert!((level(1.0, floor) - 1.0).abs() < 1e-6);
        prop_assert!(level(10f64.powf(floor / 20.0), floor).abs() < 1e-5);
        let half = level(hi / 2.0, floor);
        if half > 0.0 && y < 1.0 {
            let step = 20.0 * 2f64.log10() / -floor;
            prop_assert!((f64::from(y - half) - step).abs() < 1e-4, "{} -> {}", y, half);
        }
    }
}

proptest! {
    // Each case writes real files (in a temporary folder): fewer cases.
    #![proptest_config(config(48))]

    /// 1783ca6: caps are written in order, and a note after a value stays. After any
    /// run of picks the file holds the last cap picked, the note after the
    /// value is still there and every other line is as it was; a cap the place
    /// does not offer (X offers none) leaves the file byte for byte alone.
    #[test]
    fn caps_are_written_in_order_and_notes_stay(
        picks in prop::collection::vec((any::<bool>(), any::<prop::sample::Index>()), 1..6),
    ) {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("presets.toml");
        let seed = to_text(&Presets::default()).unwrap();
        let noted = seed.replacen("size_mb = 10.0", "size_mb = 10.0 # free tier", 1);
        prop_assert_ne!(&noted, &seed);
        std::fs::write(&path, &noted).unwrap();
        let mut last = None;
        for (offered, cap) in picks {
            let before = std::fs::read_to_string(&path).unwrap();
            if offered {
                let size = DISCORD_CAPS[cap.index(DISCORD_CAPS.len())];
                set_cap(&path, "Discord", size).unwrap();
                last = Some(size);
            } else {
                prop_assert!(set_cap(&path, "X", 100.0).is_err());
                prop_assert_eq!(std::fs::read_to_string(&path).unwrap(), before);
            }
        }
        let text = std::fs::read_to_string(&path).unwrap();
        prop_assert!(text.contains("# free tier"), "{}", text);
        let presets = load::<Presets>(&text).unwrap().value;
        let discord = presets.presets.iter().find(|p| p.name == "Discord").unwrap();
        prop_assert!((discord.size_mb - last.unwrap_or(10.0)).abs() < 1e-9, "{}", discord.size_mb);
        let others = |t: &str| t.lines().filter(|l| !l.starts_with("size_mb")).map(str::to_owned).collect::<Vec<_>>();
        prop_assert_eq!(others(&text), others(&noted));
    }

    /// 1783ca6: a note after any value in `config.toml` stays when that value is
    /// written again.
    #[test]
    fn a_note_after_a_setting_stays(value in r"(Ctrl|Alt|Shift)\+F[1-9]", note in "[a-z ]{1,12}") {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.toml");
        std::fs::write(&path, format!("version = 23\n\n[hotkeys]\nsave = \"Alt+F10\" # {note}\n")).unwrap();
        Known::default().set(&path, "hotkeys", "save", &value).unwrap();
        let text = std::fs::read_to_string(&path).unwrap();
        let expected = format!("save = \"{value}\" # {note}");
        prop_assert!(text.contains(&expected), "{}", text);
    }
}

/// The scene the app draws, from scripts of the hand, the keys and the service.
mod scene {
    use super::config;
    use glint_app::app::{App, Key, Mods, Msg};
    use glint_app::view::{Layout, view};
    use glint_core::clock::Timestamp;
    use glint_core::ipc::{Status, Target};
    use glint_core::profiles::Profiles;
    use glint_core::tokens::{Theme, Tokens};
    use glint_ui::scene::Scene;
    use glint_ui::text::Fonts;
    use proptest::prelude::*;

    const SIZE: (f64, f64) = (1344.0, 840.0);

    fn status() -> Status {
        Status {
            target: Some(Target {
                name: "Roblox".into(),
                exe: "RobloxPlayerBeta.exe".into(),
                pid: 1,
            }),
            ..Status::default()
        }
    }

    fn message() -> impl Strategy<Value = Msg> {
        let ctrl = Mods {
            ctrl: true,
            ..Mods::default()
        };
        prop_oneof![
            4 => (0.0..SIZE.0, 0.0..SIZE.1).prop_map(|(x, y)| Msg::Pointer(x, y)),
            2 => Just(Msg::Press),
            2 => Just(Msg::Release),
            1 => Just(Msg::PointerLeft),
            1 => any::<bool>().prop_map(Msg::Focused),
            2 => (1u8..=3).prop_map(move |n| Msg::Key(Key::Digit(n), ctrl)),
            1 => Just(Msg::Key(Key::Escape, Mods::default())),
            1 => (-3.0f64..3.0).prop_map(Msg::Wheel),
            1 => Just(Msg::Status(Box::new(status()))),
        ]
    }

    fn scene(app: &App, tokens: &Tokens, now: Timestamp) -> Scene {
        let mut fonts = Fonts::embedded();
        let layout = Layout::new(app, SIZE, tokens);
        view(app, &layout, now, tokens, Theme::Dark, 1.0, &mut fonts)
    }

    proptest! {
        #![proptest_config(config(64))]

        /// b790cd2: a frame that changed nothing is not drawn. The shell skips a
        /// redraw whose scene equals the one on screen while nothing animates,
        /// which is only sound if a still app draws the same scene at any
        /// later time: whenever the app says nothing is animating, time alone
        /// changes nothing it draws.
        #[test]
        fn a_still_app_draws_the_same_scene_later(
            script in prop::collection::vec((message(), 1u64..400), 0..24),
            rest in 0u64..10_000,
            later in 1u64..60_000,
        ) {
            let tokens = Tokens::builtin();
            let mut app = App::new(Some(status()), Some(Profiles::default()), false, Timestamp::ZERO);
            app.config.window.hidden.clear();
            let mut ms = 0;
            for (msg, gap) in script {
                ms += gap;
                let now = Timestamp::from_nanos(ms * 1_000_000);
                let layout = Layout::new(&app, SIZE, &tokens);
                app.update(msg, now, &layout, &tokens);
            }
            let still = Timestamp::from_nanos((ms + rest) * 1_000_000);
            if !app.animating(&tokens, still) {
                let then = Timestamp::from_nanos((ms + rest + later) * 1_000_000);
                prop_assert!(scene(&app, &tokens, still) == scene(&app, &tokens, then), "the scene moved while still");
            }
        }
    }
}

/// The app driven as a person drives it: the pointer, presses, keys, tabs and time,
/// with each scene built headless (the view fixes).
mod view {
    use super::config;
    use glint_app::app::{App, Cmd, Key, Mods, Msg, Tab};
    use glint_app::editor::Loaded;
    use glint_app::view::{Layout, Target, view};
    use glint_core::clock::Timestamp;
    use glint_core::config::TrackRole;
    use glint_core::ipc::{Status, Target as Game};
    use glint_core::library::{Entry, Index, Track};
    use glint_core::profiles::{Output, Profiles};
    use glint_core::tokens::{Theme, Tokens};
    use glint_ui::scene::{Item, Picture, Rect, Scene};
    use glint_ui::text::Fonts;
    use proptest::prelude::*;
    use std::sync::Arc;

    const SIZE: (f64, f64) = (1344.0, 840.0);

    pub(super) fn at(ms: u64) -> Timestamp {
        Timestamp::from_nanos(ms * 1_000_000)
    }

    fn ctrl() -> Mods {
        Mods {
            ctrl: true,
            ..Mods::default()
        }
    }

    pub(super) fn inside(r: Rect, (x, y): (f64, f64)) -> bool {
        x >= r.x && x < r.x + r.w && y >= r.y && y < r.y + r.h
    }

    /// The app as it starts, with Studio's sources open.
    pub(super) fn app() -> (App, Tokens) {
        let status = Status {
            target: Some(Game {
                name: "Roblox".into(),
                exe: "RobloxPlayerBeta.exe".into(),
                pid: 1,
            }),
            ..Status::default()
        };
        let mut app = App::new(
            Some(status),
            Some(Profiles::default()),
            false,
            Timestamp::ZERO,
        );
        app.config.window.hidden.clear();
        (app, Tokens::builtin())
    }

    fn step(app: &mut App, tokens: &Tokens, msg: Msg, now: Timestamp) {
        let layout = Layout::new(app, SIZE, tokens);
        app.update(msg, now, &layout, tokens);
    }

    fn click(app: &mut App, tokens: &Tokens, (x, y): (f64, f64), now: Timestamp) {
        step(app, tokens, Msg::Pointer(x, y), now);
        step(app, tokens, Msg::Press, now);
        step(app, tokens, Msg::Release, now);
    }

    fn scene(app: &App, tokens: &Tokens, now: Timestamp) -> Scene {
        let mut fonts = Fonts::embedded();
        let layout = Layout::new(app, SIZE, tokens);
        view(app, &layout, now, tokens, Theme::Dark, 1.0, &mut fonts)
    }

    /// The Clips tab over three clips, each with a mic track named `mic`.
    pub(super) fn library(mic: &str) -> (App, Tokens) {
        let (mut app, tokens) = app();
        app.tab = Tab::Clips;
        let mut index = Index::new("C:/Videos/Glint");
        for i in 0..3 {
            let id = format!("Clips/Roblox/2026-12-06_1{i}-00-00.mp4");
            index.entries.push(Entry {
                id: id.clone(),
                game: "Roblox".into(),
                started_unix_ms: 1_000 + i,
                started_local: format!("2026-12-06T1{i}:00:00"),
                duration_ms: 10_000,
                fps: 60,
                width: 1920,
                height: 1080,
                tracks: vec![
                    Track {
                        role: TrackRole::Game,
                        name: "Roblox".into(),
                        derived: false,
                    },
                    Track {
                        role: TrackRole::Mic,
                        name: mic.into(),
                        derived: false,
                    },
                ],
                thumbnail: Some(format!("{id}.thumb.png")),
                ..Entry::default()
            });
        }
        index.sort();
        app.clips.index = index;
        app.clips.today = ("2026-12-06".into(), "2026-12-05".into());
        (app, tokens)
    }

    /// What the GPU renderer takes in each frame, as its uploader does: a picture
    /// not drawn in the last 120 frames nor the last 2 s (or released past 32 MB
    /// undrawn) is uploaded, and past 8 MB staged in one frame it waits for the GPU.
    #[derive(Default)]
    struct Uploads {
        frame: u64,
        /// Key, frame last drawn, when (us), bytes.
        held: std::collections::HashMap<u64, (u64, u64, u64)>,
    }

    impl Uploads {
        const KEEP_FRAMES: u64 = 120;
        const KEEP_US: u64 = 2_000_000;
        const IDLE_BYTES: u64 = 32 << 20;
        const STAGE_BYTES: u64 = 8 << 20;

        /// New bytes this frame, shown at `t` us, and whether it would wait.
        fn frame(&mut self, scene: &Scene, t: u64) -> (u64, bool) {
            self.frame += 1;
            let (mut staged, mut new, mut waits) = (0u64, 0u64, false);
            for item in scene.backdrop.iter().chain(&scene.items) {
                let Item::Image {
                    picture, opacity, ..
                } = item
                else {
                    continue;
                };
                let bytes = u64::from(picture.width) * u64::from(picture.height) * 4;
                if *opacity <= 0.0 || bytes == 0 || (picture.bgra.len() as u64) < bytes {
                    continue;
                }
                if let Some(held) = self.held.get_mut(&picture.key) {
                    *held = (self.frame, t, held.2);
                    continue;
                }
                if staged > 0 && staged + bytes > Self::STAGE_BYTES {
                    waits = true;
                    staged = 0;
                }
                staged += bytes;
                new += bytes;
                self.held.insert(picture.key, (self.frame, t, bytes));
            }
            let mut idle: Vec<(u64, u64, u64, u64)> = self
                .held
                .iter()
                .filter(|(_, (used, _, _))| *used < self.frame)
                .map(|(k, (used, at, b))| (*k, *used, *at, *b))
                .collect();
            idle.sort_unstable_by_key(|&(k, used, _, _)| (used, k));
            let mut undrawn: u64 = idle.iter().map(|i| i.3).sum();
            for (key, used, at, bytes) in idle {
                let recent = self.frame - used <= Self::KEEP_FRAMES || t - at <= Self::KEEP_US;
                if recent && undrawn <= Self::IDLE_BYTES {
                    break;
                }
                undrawn -= bytes;
                self.held.remove(&key);
            }
            (new, waits)
        }
    }

    fn solid(key: u64, (w, h): (u32, u32)) -> Picture {
        Picture {
            key,
            width: w,
            height: h,
            bgra: Arc::from(vec![128u8; (w * h * 4) as usize]),
        }
    }

    /// Clips over 48 clips with thumbnails.
    fn many_clips(count: u64) -> (App, Tokens) {
        let (mut app, tokens) = app();
        app.tab = Tab::Clips;
        let mut index = Index::new("C:/Videos/Glint");
        for i in 0..count {
            let (d, h, m) = (6 - i / 1440 % 6, i / 60 % 24, i % 60);
            let id = format!("Clips/Roblox/2026-12-{d:02}_{h:02}-{m:02}-00.mp4");
            index.entries.push(Entry {
                id: id.clone(),
                game: "Roblox".into(),
                started_unix_ms: 1_000 + i as i64,
                started_local: format!("2026-12-{d:02}T{h:02}:{m:02}:00"),
                duration_ms: 30_000,
                fps: 60,
                width: 1920,
                height: 1080,
                thumbnail: Some(format!("{id}.thumb.png")),
                ..Entry::default()
            });
        }
        index.sort();
        app.clips.index = index;
        app.clips.today = ("2026-12-06".into(), "2026-12-05".into());
        (app, tokens)
    }

    /// The hand's place `ms` into a replay over `cards`: off the window, resting
    /// on a card long enough for its strip, sweeping it, jumping between cards
    /// 25 ms each, then resting on and sweeping another.
    fn hand(cards: &[Rect], ms: u64) -> Option<(f64, f64)> {
        let across = |i: usize, k: f64| {
            let r = cards[i % cards.len()];
            (r.x + r.w * k.clamp(0.02, 0.98), r.y + r.h / 2.0)
        };
        let swept = |from: u64, every: u64| {
            let k = ((ms - from) % every) as f64 / every as f64;
            if ((ms - from) / every).is_multiple_of(2) {
                k
            } else {
                1.0 - k
            }
        };
        match ms {
            1_000..1_600 => Some(across(0, 0.5)),
            1_600..3_000 => Some(across(0, swept(1_600, 300))),
            3_000..4_000 => Some(across(((ms - 3_000) / 25) as usize, 0.5)),
            4_000..4_600 => Some(across(3, 0.5)),
            4_600..5_400 => Some(across(3, swept(4_600, 100))),
            5_400..6_000 => Some(across(0, swept(5_400, 80))),
            _ => None,
        }
    }

    /// What the shell reads for `cmd` at `t` µs, as messages and when they come:
    /// a thumbnail 2 ms on, a strip's moments 10 ms apart, each fitted at `scale`.
    fn answer(cmd: Cmd, t: u64, scale: f64, pending: &mut Vec<(u64, Msg)>) {
        if let Cmd::LoadThumb { key, .. } = cmd {
            let k = 0x7400_0000 + pending.len() as u64 + t;
            pending.push((t + 2_000, Msg::Thumb(key, Some(solid(k, (480, 270))))));
        } else if let Cmd::LoadMoments { id, fit, .. } = cmd {
            let px = (
                (fit.0 * scale).round() as u32,
                (fit.1 * scale).round() as u32,
            );
            for m in 0..24u64 {
                let picture = solid(0x5C2B_0000_0000 + (t << 8) + m, px);
                let msg = Msg::Moment(id.clone(), m * 1_250_000, picture);
                pending.push((t + 10_000 * (m + 1), msg));
            }
        }
    }

    /// One replay of Clips at `hz` frames a second, in a window `size` logical
    /// px at `scale`, the pointer heard once a frame as the window hears a fast
    /// mouse; the tab is left at 6.5 s and come back to at 7.5 s. The most new
    /// bytes in one hover frame, how many hover frames would wait, and the
    /// bytes taken in again on coming back.
    fn hover_replay(hz: u64, size: (f64, f64), scale: f64) -> (u64, u32, u64) {
        let (mut app, tokens) = many_clips(48);
        let mut fonts = Fonts::embedded();
        let mut uploads = Uploads::default();
        let mut pending: Vec<(u64, Msg)> = Vec::new();
        let (mut hover_most, mut hover_waits, mut back_bytes) = (0u64, 0u32, 0u64);
        let cards: Vec<Rect> = Layout::new(&app, size, &tokens)
            .clips
            .spots
            .iter()
            .map(|s| s.rect)
            .collect();
        assert!(cards.len() >= 8, "a screenful of cards: {}", cards.len());
        let mut t = 0;
        while t < 8_000_000 {
            let now = Timestamp::from_nanos(t * 1000);
            let away = (6_500_000..7_500_000).contains(&t);
            app.tab = if away { Tab::Studio } else { Tab::Clips };
            let (due, later): (Vec<_>, Vec<_>) = pending.into_iter().partition(|(at, _)| *at <= t);
            pending = later;
            let mut msgs: Vec<Msg> = due.into_iter().map(|(_, m)| m).collect();
            msgs.push(hand(&cards, t / 1000).map_or(Msg::PointerLeft, |(x, y)| Msg::Pointer(x, y)));
            let mut cmds = Vec::new();
            for msg in msgs {
                let layout = Layout::new(&app, size, &tokens);
                cmds.extend(app.update(msg, now, &layout, &tokens));
            }
            // As the shell does: what the screen shows may need reading, and the
            // frame may start a strip.
            cmds.extend(app.wants(&Layout::new(&app, size, &tokens)));
            cmds.extend(app.frame(now, &tokens));
            for cmd in cmds {
                answer(cmd, t, scale, &mut pending);
            }
            let layout = Layout::new(&app, size, &tokens);
            let scene = view(
                &app,
                &layout,
                now,
                &tokens,
                Theme::Dark,
                scale as f32,
                &mut fonts,
            );
            let (new, waits) = uploads.frame(&scene, t);
            if (1_000_000..6_000_000).contains(&t) {
                hover_most = hover_most.max(new);
                hover_waits += u32::from(waits);
            }
            if (7_500_000..7_600_000).contains(&t) {
                back_bytes += new;
            }
            t += 1_000_000 / hz;
        }
        (hover_most, hover_waits, back_bytes)
    }

    /// The CPU's time per frame on Clips over `count` clips at 360 Hz, the pointer
    /// moving as in the replay: what the shell does each frame (messages, the
    /// layout, the reads it asks for, the scene), not the reads themselves; and
    /// the commands sent, by kind.
    fn frame_cost(
        count: u64,
    ) -> (
        std::time::Duration,
        std::time::Duration,
        std::collections::BTreeMap<String, u32>,
    ) {
        let (mut app, tokens) = many_clips(count);
        let mut fonts = Fonts::embedded();
        let size = (1344.0, 840.0);
        let cards: Vec<Rect> = Layout::new(&app, size, &tokens)
            .clips
            .spots
            .iter()
            .map(|s| s.rect)
            .collect();
        let mut pending: Vec<(u64, Msg)> = Vec::new();
        let (mut total, mut most) = (std::time::Duration::ZERO, std::time::Duration::ZERO);
        let mut sent = std::collections::BTreeMap::<String, u32>::new();
        let frames = 2_000u32;
        for f in 0..frames {
            let t = u64::from(f) * 1_000_000 / 360;
            let now = Timestamp::from_nanos(t * 1000);
            let (due, later): (Vec<_>, Vec<_>) = pending.into_iter().partition(|(at, _)| *at <= t);
            pending = later;
            let mut msgs: Vec<Msg> = due.into_iter().map(|(_, m)| m).collect();
            msgs.push(hand(&cards, t / 1000).map_or(Msg::PointerLeft, |(x, y)| Msg::Pointer(x, y)));
            let started = std::time::Instant::now();
            let mut cmds = Vec::new();
            for msg in msgs {
                let layout = Layout::new(&app, size, &tokens);
                cmds.extend(app.update(msg, now, &layout, &tokens));
            }
            cmds.extend(app.wants(&Layout::new(&app, size, &tokens)));
            cmds.extend(app.frame(now, &tokens));
            let layout = Layout::new(&app, size, &tokens);
            let scene = view(&app, &layout, now, &tokens, Theme::Dark, 1.0, &mut fonts);
            let spent = started.elapsed();
            drop(scene);
            total += spent;
            most = most.max(spent);
            for cmd in cmds {
                let name = format!("{cmd:?}");
                let kind = name.split(['(', ' ', '{']).next().unwrap_or_default();
                *sent.entry(kind.to_owned()).or_default() += 1;
                answer(cmd, t, 1.0, &mut pending);
            }
        }
        (total / frames, most, sent)
    }

    /// A measurement, not a rule: run with --release --ignored --nocapture.
    #[test]
    #[ignore = "a measurement: --release --ignored --nocapture"]
    fn frame_cost_by_library_size() {
        for count in [48, 500, 2_000, 8_000] {
            let (mean, most, sent) = frame_cost(count);
            eprintln!(
                "{count} clips: {:.3} ms a frame, slowest {:.3} ms, sending {sent:?}",
                mean.as_secs_f64() * 1000.0,
                most.as_secs_f64() * 1000.0
            );
        }
    }

    /// A measurement, not a rule: run with --ignored --nocapture.
    #[test]
    #[ignore = "a measurement: --ignored --nocapture"]
    fn hover_uploads_measured() {
        for (hz, size, scale) in [
            (360, (1344.0, 840.0), 1.0),
            (60, (1344.0, 840.0), 1.0),
            (360, (2560.0, 1400.0), 1.0),
            (60, (2560.0, 1400.0), 1.0),
            (360, (1707.0, 933.0), 1.5),
        ] {
            let (most, waits, back) = hover_replay(hz, size, scale);
            eprintln!(
                "{hz} Hz {size:?} x{scale}: hover most {:.2} MB in a frame, {waits} hover frames wait; back to the tab: {:.2} MB",
                most as f64 / 1_048_576.0,
                back as f64 / 1_048_576.0
            );
        }
    }

    /// A clip open in the editor, paused, its mic track named `mic`.
    pub(super) fn editing(mic: &str) -> (App, Tokens) {
        let (mut app, tokens) = library(mic);
        step(
            &mut app,
            &tokens,
            Msg::Key(Key::Right, Mods::default()),
            at(1),
        );
        step(
            &mut app,
            &tokens,
            Msg::Key(Key::Enter, Mods::default()),
            at(2),
        );
        let id = app.clips.opened.as_ref().expect("open").id.clone();
        let loaded = Loaded {
            id,
            edits: Ok(None),
            peaks: None,
            webcam: None,
            measured: None,
        };
        step(
            &mut app,
            &tokens,
            Msg::EditorLoaded(Box::new(loaded)),
            at(3),
        );
        // Paused, as a clip opened to edit is looked at first.
        step(
            &mut app,
            &tokens,
            Msg::Key(Key::Space, Mods::default()),
            at(4),
        );
        (app, tokens)
    }

    fn panel_open(app: &App) -> bool {
        app.editor.as_ref().is_some_and(|e| e.panel)
    }

    /// Something a person does with the keyboard (Ctrl+E opens the export panel
    /// and exports), or a wait.
    #[derive(Clone, Copy, Debug)]
    enum Act {
        Tab(u8),
        Play,
        Export,
        Wait(u64),
    }

    fn act() -> impl Strategy<Value = Act> {
        prop_oneof![
            3 => (1u8..=3).prop_map(Act::Tab),
            2 => Just(Act::Play),
            1 => Just(Act::Export),
            2 => (1u64..3_000).prop_map(Act::Wait),
        ]
    }

    proptest! {
            #![proptest_config(config(48))]

            /// 68d9bf0, 06de526, 0abe888: away from its tab an open clip waits, paused
            /// where it was, its export panel closed, still open for the return; back
            /// on its tab, once still, the scene names its paused frame. Over any run
            /// of tab switches, play and pause, the export panel's key and waits.
            #[test]
            fn away_from_its_tab_a_clip_waits_paused_and_open(
                script in prop::collection::vec(act(), 1..30),
            ) {
                let (mut app, tokens) = editing("Mic");
                let frame = Picture {
                    key: 0x9100_0000_0010_0001,
                    width: 1920,
                    height: 1080,
                    bgra: Arc::from(Vec::new()),
                };
                app.player_frame = Some(frame.clone());
                let mut ms = 10;
                for a in &script {
                    ms += 10;
                    let key = match *a {
                        Act::Tab(n) => Some((Key::Digit(n), ctrl())),
                        Act::Play => Some((Key::Space, Mods::default())),
                        Act::Export => Some((Key::Letter('E'), ctrl())),
                        Act::Wait(d) => {
                            ms += d;
                            None
                        }
                    };
                    if let Some((k, mods)) = key {
                        step(&mut app, &tokens, Msg::Key(k, mods), at(ms));
                    }
                    prop_assert!(app.clips.opened.is_some(), "the clip closed after {:?}", a);
                    if app.tab != Tab::Clips {
                        let t = &app.playback.transport;
                        prop_assert!(!t.playing, "playing on {:?}", app.tab);
                        prop_assert_eq!(t.position(at(ms)), t.position(at(ms + 5_000)));
                        prop_assert!(!panel_open(&app), "the export panel open on {:?}", app.tab);
                    }
                }
                step(&mut app, &tokens, Msg::Key(Key::Digit(2), ctrl()), at(ms + 10));
                if !app.playback.transport.playing {
                    let still = at(ms + 60_000);
                    let names = scene(&app, &tokens, still).items.iter().any(|i| {
                        matches!(i, Item::Image { picture, .. } if picture.key == frame.key)
                    });
                    prop_assert!(names, "the paused frame is not drawn on return");
                }
            }

            /// 8942653: with the export panel open and a crop chosen, the whole picture
            /// holds the crop: every point on the picture that no other control takes
            /// takes hold of the crop, so a near miss moves it rather than closing
            /// the panel. Over every crop shape offered.
            #[test]
            fn with_a_crop_the_whole_picture_holds_it(
                shape in any::<prop::sample::Index>(),
                points in prop::collection::vec((0.0f64..1.0, 0.0f64..1.0), 1..24),
            ) {
                let (mut app, tokens) = editing("Mic");
    let button = Layout::new(&app, SIZE, &tokens).clips.player.as_ref().expect("player").share;
    click(&mut app, &tokens, button.center(), at(700));
                prop_assert!(panel_open(&app));
                let layout = Layout::new(&app, SIZE, &tokens);
                let panel = layout.clips.player.as_ref().and_then(|p| p.panel.clone()).expect("panel");
                let crops: Vec<Rect> = panel.shapes.iter().filter(|(a, _)| a.is_some()).map(|(_, r)| *r).collect();
                let r = crops[shape.index(crops.len())];
                click(&mut app, &tokens, r.center(), at(800));
                let layout = Layout::new(&app, SIZE, &tokens);
                let player = layout.clips.player.clone().expect("player");
                prop_assert!(player.crop.is_some(), "no crop shown for the shape chosen");
                let picture = player.picture;
                let others: Vec<Rect> = layout.order.iter().map(|(r, _)| *r).chain(player.panel.iter().map(|p| p.rect)).collect();
                for (fx, fy) in points {
                    let p = (picture.x + fx * picture.w, picture.y + fy * picture.h);
                    if others.iter().any(|r| inside(*r, p)) {
                        continue;
                    }
                    prop_assert_eq!(layout.hit(p.0, p.1), Target::Crop, "at {:?} on {:?}", p, picture);
                }
            }
        }

    proptest! {
        #![proptest_config(config(64))]

        /// 65c836c: the title bar works from every tab, at any window size and
        /// with the Island open or not: its minimize, maximize and close take the
        /// hand, and the strip around them moves the window.
        #[test]
        fn the_title_bar_works_from_every_tab_at_any_size(
            tab in 0usize..3,
            island in any::<bool>(),
            grow in (0.0f64..1.5, 0.0f64..1.5),
            xs in prop::collection::vec(0.0f64..1.0, 1..16),
        ) {
            let (mut app, tokens) = app();
            app.tab = Tab::ALL[tab];
            let [w, h] = tokens.layout.window_min;
            let size = (w * (1.0 + grow.0), h * (1.0 + grow.1));
            if island {
                let nav = Layout::new(&app, size, &tokens).chrome.nav.center();
                let layout = Layout::new(&app, size, &tokens);
                for msg in [Msg::Pointer(nav.0, nav.1), Msg::Press, Msg::Release] {
                    app.update(msg, at(10), &layout, &tokens);
                }
            }
            let l = Layout::new(&app, size, &tokens);
            let c = &l.chrome;
            for (r, t) in [(c.minimize, Target::Minimize), (c.maximize, Target::Maximize), (c.close, Target::Close)] {
                let (x, y) = r.center();
                prop_assert_eq!(l.hit(x, y), t, "on {:?} at {:?}", app.tab, size);
            }
            let mut taken = vec![c.nav, c.idle, c.ring, c.minimize, c.maximize, c.close];
            if c.opened {
                taken.push(c.open);
                taken.extend(c.tabs);
            }
            let y = c.strip.y + c.strip.h / 2.0;
            for fx in xs {
                let p = (c.strip.x + fx * c.strip.w, y);
                if taken.iter().any(|r| inside(*r, p)) {
                    continue;
                }
                prop_assert_eq!(l.hit(p.0, p.1), Target::Drag, "at {:?} on {:?}, {:?}", p, app.tab, size);
            }
        }
    }

    proptest! {
        #![proptest_config(config(256))]

        /// 931fdf0: the game's video is its own only where it differs from
        /// System's. A profile that leaves the size or the rate open, or stores
        /// System's own, is not the game's; one that stores another is.
        #[test]
        fn a_games_video_is_its_own_only_where_it_differs(
            height in prop::sample::select(&[720u32, 1080, 1440, 2160][..]),
            fps in prop::sample::select(&[30u32, 60, 120, 144][..]),
            stored in (0usize..3, 0usize..3),
            width in prop::sample::select(&[0u32, 1920][..]),
        ) {
            let (mut app, _) = app();
            app.config.encode.height = height;
            app.config.encode.fps = fps;
            let h = [0, height, height / 2 * 3][stored.0];
            let f = [0, fps, fps + 15][stored.1];
            app.studio.profile.output = Output { width, height: h, fps: f };
            let differs = width != 0 || stored.0 == 2 || stored.1 == 2;
            prop_assert_eq!(app.own_video(), differs);
        }
    }
}

/// The hand's light and the keyboard's ring over pointer paths and key runs, drawn
/// as the shell draws (each scene's washes kept for when the hand leaves).
mod hand {
    use super::config;
    use super::view::{app, at, editing, inside, library};
    use glint_app::app::{App, Key, Mods, Msg, Tab};
    use glint_app::view::{Layout, view};
    use glint_core::clock::Timestamp;
    use glint_core::tokens::{Theme, Tokens};
    use glint_ui::scene::{Item, Rect, Scene};
    use glint_ui::text::Fonts;
    use proptest::prelude::*;
    use std::collections::BTreeMap;

    const SIZE: (f64, f64) = (1344.0, 840.0);

    /// Draws `app` at `now` as the shell does: the scene, then its washes kept.
    fn draw(app: &mut App, tokens: &Tokens, now: Timestamp) -> Scene {
        let mut fonts = Fonts::embedded();
        let layout = Layout::new(app, SIZE, tokens);
        let scene = view(app, &layout, now, tokens, Theme::Dark, 1.0, &mut fonts);
        let hover = app.hover;
        app.touch
            .keep(&scene.items, layout.regions(), hover, now, tokens);
        scene
    }

    /// Something of a control's own that comes and goes under the hand.
    fn lit(item: &Item) -> bool {
        matches!(item, Item::Fill { .. })
            && (item.id().contains("hover") || item.id() == "chosen fading")
    }

    /// The strongest light of each name in `scene`.
    fn lights(scene: &Scene) -> BTreeMap<&'static str, f64> {
        let mut out = BTreeMap::new();
        for item in scene.items.iter().filter(|i| lit(i)) {
            let o = out.entry(item.id()).or_insert(0.0f64);
            *o = o.max(item.opacity());
        }
        out
    }

    fn same(a: Rect, b: Rect) -> bool {
        (a.x - b.x).abs() < 1.0
            && (a.y - b.y).abs() < 1.0
            && (a.w - b.w).abs() < 1.0
            && (a.h - b.h).abs() < 1.0
    }

    /// A light drawn under an opaque fill of its own shape cannot be seen.
    fn hidden(scene: &Scene) -> Option<(&'static str, &'static str)> {
        let items = &scene.items;
        items
            .iter()
            .enumerate()
            .filter(|(_, i)| lit(i) && i.opacity() > 0.0)
            .find_map(|(n, light)| {
                items[n + 1..].iter().find_map(|cover| {
                    let Item::Fill {
                        id,
                        rect,
                        opacity,
                        stroke,
                        ..
                    } = cover
                    else {
                        return None;
                    };
                    let opaque = *stroke == 0.0 && *opacity >= 0.9 && !lit(cover);
                    (opaque && same(*rect, light.bounds())).then_some((light.id(), *id))
                })
            })
    }

    fn start(tab: usize) -> (App, Tokens) {
        match tab {
            0 => app(),
            1 => editing("Mic"),
            _ => {
                let (mut app, tokens) = app();
                app.tab = Tab::System;
                (app, tokens)
            }
        }
    }

    proptest! {
        #![proptest_config(config(32))]

        /// d4d3240, ce5fb47, cddfe58, 295e3b2: every control's light comes and
        /// goes rather than blinking, and fades out where it was drawn. Over any
        /// path of the hand across Studio's, the editor's and System's controls,
        /// no light jumps between nothing and whole from one frame to the next,
        /// and none is drawn under an opaque fill of its own shape (where a fade
        /// put back under the control's accent could not show).
        #[test]
        fn the_hands_light_comes_and_goes_where_it_is_drawn(
            tab in 0usize..3,
            path in prop::collection::vec((any::<prop::sample::Index>(), 20u64..400), 1..10),
        ) {
            let (mut app, tokens) = start(tab);
            let mut ms = 1_000;
            let mut before = lights(&draw(&mut app, &tokens, at(ms)));
            for (pick, dwell) in path {
                let layout = Layout::new(&app, SIZE, &tokens);
                if layout.order.is_empty() {
                    break;
                }
                let (x, y) = layout.order[pick.index(layout.order.len())].0.center();
                app.update(Msg::Pointer(x, y), at(ms), &layout, &tokens);
                for t in [ms, ms + 16, ms + 33, ms + dwell] {
                    let scene = draw(&mut app, &tokens, at(t));
                    prop_assert_eq!(hidden(&scene), None, "at {} ms", t);
                    let now = lights(&scene);
                    for id in before.keys().chain(now.keys()) {
                        let (a, b) = (before.get(id).copied().unwrap_or(0.0), now.get(id).copied().unwrap_or(0.0));
                        let blink = (a < 0.05 && b > 0.95) || (a > 0.95 && b < 0.05);
                        prop_assert!(!blink || t == ms + dwell, "{} went {} -> {} at {} ms", id, a, b, t);
                    }
                    before = now;
                }
                ms += dwell;
            }
        }

        /// 1d063b9, 49a4429: wherever the keyboard is, its ring shows. After any run
        /// of Tab and Shift+Tab on the clips grid or in the open clip, once the
        /// ring has come to rest, a ring (a field's own, for the search) is drawn on the control that has the
        /// keyboard.
        #[test]
        fn wherever_the_keyboard_is_its_ring_shows(
            open in any::<bool>(),
            keys in prop::collection::vec(any::<bool>(), 1..16),
        ) {
            let (mut app, tokens) = if open { editing("Mic") } else { library("Mic") };
            let mut ms = 10;
            for back in keys {
                ms += 40;
                let mods = Mods { shift: back, ..Mods::default() };
                let layout = Layout::new(&app, SIZE, &tokens);
                app.update(Msg::Key(Key::Tab, mods), at(ms), &layout, &tokens);
            }
            let Some(focus) = app.focus else { return Ok(()) };
            let layout = Layout::new(&app, SIZE, &tokens);
            let Some(&(spot, _)) = layout.order.iter().find(|(_, t)| t.same(focus)) else {
                return Ok(());
            };
            let scene = draw(&mut app, &tokens, at(ms + 5_000));
            let ringed = scene.items.iter().any(|i| {
                (i.id() == "focus" || i.id().ends_with(" focus")) && i.opacity() > 0.0 && inside(i.bounds(), spot.center())
            });
            prop_assert!(ringed, "no ring on {:?} at {:?}", focus, spot);
        }
    }

    proptest! {
        #![proptest_config(config(32))]

        /// bb986bf: every panel keeps a gutter. At any window size, the open clip's
        /// panel, its picture and its timeline keep the gutter from the window's
        /// sides.
        #[test]
        fn the_open_clip_keeps_its_gutter_at_any_size(grow in (0.0f64..1.5, 0.0f64..1.5)) {
            let (app, tokens) = editing("Mic");
            let [w, h] = tokens.layout.window_min;
            let size = (w * (1.0 + grow.0), h * (1.0 + grow.1));
            let layout = Layout::new(&app, size, &tokens);
            let p = layout.clips.player.expect("player");
            let g = tokens.layout.gutter;
            for (name, r) in [("area", p.area), ("video", p.video), ("picture", p.picture), ("scrub", p.scrub), ("film", p.film)] {
                prop_assert!(r.x >= g - 0.5 && r.x + r.w <= size.0 - g + 0.5, "{} {:?} at {:?}", name, r, size);
            }
        }
    }
}

/// What the layout keeps at any window size and with any names.
mod fit {
    use super::config;
    use super::view::{app, editing, library};
    use glint_app::app::App;
    use glint_app::view::{Layout, view};
    use glint_core::clock::Timestamp;
    use glint_core::tokens::{Theme, Tokens};
    use glint_ui::scene::{Item, Picture, Rect, Scene};
    use glint_ui::text::Fonts;
    use proptest::prelude::*;
    use std::sync::Arc;

    fn scene_at(app: &App, tokens: &Tokens, size: (f64, f64)) -> (Layout, Scene) {
        let mut fonts = Fonts::embedded();
        let layout = Layout::new(app, size, tokens);
        let now = Timestamp::from_nanos(60_000_000_000);
        let scene = view(app, &layout, now, tokens, Theme::Dark, 1.0, &mut fonts);
        (layout, scene)
    }

    fn size(tokens: &Tokens, grow: (f64, f64)) -> (f64, f64) {
        let [w, h] = tokens.layout.window_min;
        (w * (1.0 + grow.0), h * (1.0 + grow.1))
    }

    fn holds(outer: Rect, inner: Rect) -> bool {
        inner.x >= outer.x - 0.5
            && inner.y >= outer.y - 0.5
            && inner.x + inner.w <= outer.x + outer.w + 0.5
            && inner.y + inner.h <= outer.y + outer.h + 0.5
    }

    proptest! {
        #![proptest_config(config(32))]

        /// 9572e46: names give way to their buttons. Whatever a device is called
        /// and however wide the window, a track's name in the open clip ends
        /// before its mute button.
        #[test]
        fn a_track_name_ends_before_its_buttons(
            name in "[A-Za-z0-9 ()+-]{1,90}",
            grow in (0.0f64..1.0, 0.0f64..0.5),
        ) {
            let (app, tokens) = editing(&name);
            let size = size(&tokens, grow);
            let (layout, scene) = scene_at(&app, &tokens, size);
            let player = layout.clips.player.expect("player");
            let mut seen = 0;
            for item in &scene.items {
                let Item::Text { id: "track name", x, run, .. } = item else { continue };
                let b = item.bounds();
                let cy = b.y + b.h / 2.0;
                let Some(spot) = player.tracks.iter().find(|s| cy >= s.row.y && cy <= s.row.y + s.row.h) else {
                    continue;
                };
                seen += 1;
                prop_assert!(x + f64::from(run.width) <= spot.mute.x + 0.5, "{:?} runs to {} past its mute at {}", name, x + f64::from(run.width), spot.mute.x);
            }
            prop_assert!(seen > 0, "no track names drawn");
        }

        /// e928d98: the canvas is square, as the recording is. At any window
        /// size, whatever is drawn in the canvas's own shape has the canvas's
        /// corners (`shape.radius_canvas`, 0).
        #[test]
        fn the_canvas_is_square_at_any_size(grow in (0.0f64..1.5, 0.0f64..1.5)) {
            let (app, tokens) = app();
            let size = size(&tokens, grow);
            let (layout, scene) = scene_at(&app, &tokens, size);
            let canvas = layout.canvas;
            let same = |r: Rect| (r.x - canvas.x).abs() < 1.0 && (r.y - canvas.y).abs() < 1.0 && (r.w - canvas.w).abs() < 1.0 && (r.h - canvas.h).abs() < 1.0;
            let mut seen = 0;
            for item in scene.items.iter().chain(&scene.backdrop) {
                let (Item::Glass { rect, radius, .. } | Item::Fill { rect, radius, .. }) = item else { continue };
                if same(*rect) {
                    seen += 1;
                    prop_assert!((radius - tokens.shape.radius_canvas).abs() < 1e-9, "{} has corners of {}", item.id(), radius);
                }
            }
            prop_assert!(seen > 0, "nothing drawn in the canvas's shape");
        }

        /// 7e6f9ef: text keeps its contrast over pictures. At any window size and
        /// scroll of the clips grid, no words sit straight on a clip's thumbnail:
        /// something of the card is drawn between them, under the words.
        #[test]
        fn no_words_sit_straight_on_a_thumbnail(
            grow in (0.0f64..1.5, 0.0f64..1.5),
            wheel in -6.0f64..0.0,
        ) {
            let (mut app, tokens) = library("Mic");
            for (n, e) in app.clips.index.entries.clone().iter().enumerate() {
                let picture = Picture { key: 0x7400 + n as u64, width: 320, height: 180, bgra: Arc::from(Vec::new()) };
                app.clips.take_thumb(e.thumbnail.clone().expect("thumbnail"), Some(picture));
            }
            let size = size(&tokens, grow);
            let layout = Layout::new(&app, size, &tokens);
            app.update(glint_app::app::Msg::Wheel(wheel), Timestamp::from_nanos(1_000_000), &layout, &tokens);
            let (_, scene) = scene_at(&app, &tokens, size);
            let items = &scene.items;
            let mut seen = 0;
            for (j, thumb) in items.iter().enumerate() {
                let (Item::Thumb { rect, .. } | Item::Image { rect, .. }) = thumb else { continue };
                if rect.w < 64.0 {
                    continue; // a glyph, not a picture
                }
                for (i, text) in items.iter().enumerate().skip(j + 1) {
                    if !matches!(text, Item::Text { .. }) || !rect.meets(&text.bounds()) {
                        continue;
                    }
                    seen += 1;
                    let under = items[j + 1..i].iter().any(|k| {
                        matches!(k, Item::Glass { .. } | Item::Fill { .. }) && k.opacity() > 0.0 && holds(k.bounds(), text.bounds())
                    });
                    prop_assert!(under, "{} sits straight on a thumbnail", text.id());
                }
            }
            prop_assert!(seen > 0, "no words over a thumbnail");
        }
    }
}

/// The lenses that open over what the hand or a choice is on.
mod lens {
    use super::config;
    use super::view::{app, at, library};
    use glint_app::app::Msg;
    use glint_app::presence::Slot;
    use glint_app::view::Layout;
    use proptest::prelude::*;

    const SIZE: (f64, f64) = (1344.0, 840.0);

    fn point(
        app: &mut glint_app::app::App,
        tokens: &glint_core::tokens::Tokens,
        (x, y): (f64, f64),
        ms: u64,
    ) {
        let layout = Layout::new(app, SIZE, tokens);
        app.update(Msg::Pointer(x, y), at(ms), &layout, tokens);
    }

    proptest! {
        #![proptest_config(config(48))]

        /// 143e18d: a card stays lifted between its beads. Wherever the hand
        /// wanders over a card and its lens (between beads, over them, across
        /// the card), the lens stays that card's and the card stays lifted; off
        /// both, it settles.
        #[test]
        fn a_card_stays_lifted_while_the_hand_is_on_it_or_its_lens(
            card in any::<prop::sample::Index>(),
            path in prop::collection::vec((any::<bool>(), 0.0f64..1.0, 0.0f64..1.0, 1u64..600), 1..12),
        ) {
            let (mut app, tokens) = library("Mic");
            let spots = Layout::new(&app, SIZE, &tokens).clips.spots;
            let spot = spots[card.index(spots.len())].clone();
            let id = app.clips.index.entries[spot.entry].id.clone();
            point(&mut app, &tokens, spot.rect.center(), 100);
            let lens = Layout::new(&app, SIZE, &tokens).clips.lens.expect("its lens");
            prop_assert_eq!(lens.entry, spot.entry);
            let mut ms = 100;
            for (on_lens, fx, fy, dwell) in path {
                ms += dwell;
                let r = if on_lens { lens.rect } else { spot.rect };
                point(&mut app, &tokens, (r.x + fx * r.w, r.y + fy * r.h), ms);
                let now = Layout::new(&app, SIZE, &tokens).clips.lens.map(|l| l.entry);
                prop_assert_eq!(now, Some(spot.entry), "the lens left at {} ms", ms);
            }
            prop_assert!((app.lift.at(&id, at(ms + 2_000)).unwrap_or(0.0) - 1.0).abs() < 1e-6, "not lifted");
            point(&mut app, &tokens, (1.0, SIZE.1 - 1.0), ms + 2_000);
            prop_assert!(app.lift.at(&id, at(ms + 5_000)).unwrap_or(0.0).abs() < 1e-6, "not settled");
        }

        /// cff5ec9: a source moved forward or back keeps its lens. Over any run of
        /// moves and choices in Studio, the lens grows again exactly when the
        /// source chosen is another one, never because the same one moved.
        #[test]
        fn the_studio_lens_grows_only_for_another_source(
            first in any::<prop::sample::Index>(),
            ops in prop::collection::vec(prop_oneof![
                any::<bool>().prop_map(Ok),
                any::<prop::sample::Index>().prop_map(Err),
            ], 1..12),
        ) {
            let (mut app, tokens) = app();
            let n = app.studio.profile.sources().len();
            prop_assert!(n >= 2);
            app.studio.selected = Some(first.index(n));
            point(&mut app, &tokens, (1.0, 1.0), 100);
            let mut ms = 100;
            for op in ops {
                ms += 2_000;
                prop_assert!(!app.presence.coming(Slot::Lens, at(ms)));
                let chosen = |app: &glint_app::app::App| app.studio.selected.map(|i| app.studio.profile.sources()[i].clone());
                let before = chosen(&app);
                match op {
                    Ok(forward) => {
                        app.studio.reorder(forward);
                    }
                    Err(pick) => app.studio.selected = Some(pick.index(n)),
                }
                point(&mut app, &tokens, (1.0, 1.0), ms);
                let after = chosen(&app);
                prop_assert_eq!(app.presence.coming(Slot::Lens, at(ms + 10)), after != before, "{:?} -> {:?}", before, after);
            }
        }

        /// the lens and what it opens keep clear of their source.
        /// Wherever the camera sits on the canvas, at most a third of its height,
        /// in any window from the smallest, with the sources open or closed: the
        /// lens lies in the window and covers neither the camera nor its handles,
        /// and the Transform popover opened from it never covers the camera, nor
        /// the lens unless the window has no room for it over or under the lens.
        #[test]
        fn the_studio_lens_and_its_popover_keep_clear_of_their_source(
            (fx, fy, tall) in (0.0f64..1.0, 0.0f64..1.0, 0.1f64..0.34),
            grow in (0.0f64..0.6, 0.0f64..0.6),
            open in any::<bool>(),
        ) {
            use glint_app::field::Field;
            use glint_core::config::Panel;
            let (mut app, tokens) = app();
            if !open {
                app.config.window.hidden.push(Panel::Sources);
            }
            let [w, h] = tokens.layout.window_min;
            let size = (w * (1.0 + grow.0), h * (1.0 + grow.1));
            app.studio.selected = Some(1);
            let (fw, fh) = app.studio.frame();
            let (fw, fh) = (f64::from(fw), f64::from(fh));
            app.studio.set_part(Field::Tall, tall * fh);
            let width = app.studio.part(Field::Width);
            app.studio.set_part(Field::Left, fx * (fw - width));
            app.studio.set_part(Field::Top, fy * fh * (1.0 - tall));
            let l = Layout::new(&app, size, &tokens);
            let (lens, around) = (l.studio.lens.expect("its lens"), l.studio.around.expect("its source"));
            let window = glint_ui::scene::Rect::new(0.0, 0.0, size.0, size.1);
            prop_assert!(window.holds(&lens, 0.5), "{:?} outside {:?}", lens, size);
            prop_assert!(!lens.meets(&around), "{:?} covers {:?}", lens, around);
            let button = l.studio.transform.expect("its transform");
            app.update(Msg::Pointer(button.center().0, button.center().1), at(100), &l, &tokens);
            let l = Layout::new(&app, size, &tokens);
            app.update(Msg::Press, at(100), &l, &tokens);
            app.update(Msg::Release, at(100), &l, &tokens);
            let l = Layout::new(&app, size, &tokens);
            let pop = l.studio.popover.expect("its popover").rect;
            prop_assert!(!pop.meets(&around), "{:?} covers {:?}", pop, around);
            // Over the lens only where the content has no room for the popover on
            // either side of it.
            let (c, s) = (l.chrome.content, &tokens.space);
            let over = lens.y - s.xs - (c.y + s.sm);
            let under = c.y + c.h - s.sm - (lens.y + lens.h + s.xs);
            let no_room = over < pop.h && under < pop.h;
            prop_assert!(!pop.meets(&lens) || no_room, "{:?} covers the lens {:?}", pop, lens);
        }
    }
}

/// The export panel's places and caps, picked by the hand.
mod caps {
    use super::config;
    use super::view::{at, editing};
    use glint_app::app::{App, Cmd, Msg};
    use glint_app::view::Layout;
    use glint_core::tokens::Tokens;
    use proptest::prelude::*;

    const SIZE: (f64, f64) = (1344.0, 840.0);

    fn click(app: &mut App, tokens: &Tokens, (x, y): (f64, f64), ms: u64) -> Vec<Cmd> {
        let mut out = Vec::new();
        for msg in [Msg::Pointer(x, y), Msg::Press, Msg::Release] {
            let layout = Layout::new(app, SIZE, tokens);
            out.extend(app.update(msg, at(ms), &layout, tokens));
        }
        out
    }

    proptest! {
        #![proptest_config(config(48))]

        /// bd3951b, b2a704b: a cap picked stands at once, for the session. Over any
        /// run of places and caps picked in the export panel, each cap the app
        /// asks the shell to keep is the chosen place's cap already, before any
        /// file is read back, and the app asks only when the cap changes.
        #[test]
        fn a_cap_picked_stands_before_the_file_is_read(
            picks in prop::collection::vec((any::<bool>(), any::<prop::sample::Index>()), 1..16),
        ) {
            let (mut app, tokens) = editing("Mic");
            let button = Layout::new(&app, SIZE, &tokens).clips.player.as_ref().expect("player").share;
            click(&mut app, &tokens, button.center(), 100);
            let mut ms = 2_000;
            for (place, pick) in picks {
                ms += 100;
                let layout = Layout::new(&app, SIZE, &tokens);
                let Some(panel) = layout.clips.player.as_ref().and_then(|p| p.panel.clone()) else {
                    break;
                };
                let spots: Vec<_> = if place { panel.tiles.iter().map(|(_, r)| *r).collect() } else { panel.caps.iter().map(|(_, r)| *r).collect() };
                if spots.is_empty() {
                    continue;
                }
                let before = app.render_to.map(|d| app.presets.presets[d].size_mb);
                let cmds = click(&mut app, &tokens, spots[pick.index(spots.len())].center(), ms);
                let asked: Vec<f64> = cmds
                    .iter()
                    .filter_map(|c| if let Cmd::SetCap { size_mb, .. } = c { Some(*size_mb) } else { None })
                    .collect();
                prop_assert!(asked.len() <= 1, "{:?}", cmds);
                if let Some(&cap) = asked.first() {
                    let d = app.render_to.expect("a place chosen");
                    prop_assert_eq!(app.presets.presets[d].size_mb, cap);
                    prop_assert_ne!(before, Some(cap), "asked to keep the cap it had");
                }
            }
        }
    }
}

/// System's pages at any window size.
mod system {
    use super::config;
    use super::view::app;
    use glint_app::app::Tab;
    use glint_app::system::Page;
    use glint_app::view::Layout;
    use proptest::prelude::*;

    proptest! {
        #![proptest_config(config(64))]

        /// 969d788: a settings card holds its marks clear of the rim. On every
        /// page at any window size, each row keeps `space.xl` from its card's
        /// sides, a changed setting's dot sits inside its card at least
        /// `space.sm` from the rim, and the page's name lines up with the cards.
        #[test]
        fn a_settings_card_holds_its_rows_clear_of_the_rim(
            page in 0usize..Page::ALL.len(),
            grow in (0.0f64..1.5, 0.0f64..1.5),
        ) {
            let (mut app, tokens) = app();
            app.tab = Tab::System;
            app.system.page = Page::ALL[page];
            // Settings changed from their defaults, so their cards carry marks.
            app.config.buffer.seconds = 45;
            app.config.encode.fps = 30;
            app.config.overlay.hud = !app.config.overlay.hud;
            app.config.capture.desktop = !app.config.capture.desktop;
            let [w, h] = tokens.layout.window_min;
            let size = (w * (1.0 + grow.0), h * (1.0 + grow.1));
            let l = Layout::new(&app, size, &tokens).system;
            let s = &tokens.space;
            prop_assert!((l.title.x - l.panel.x).abs() < 0.5, "{:?} title off the cards' edge", app.system.page);
            for row in &l.rows {
                let r = row.rect;
                let card = l.cards.iter().find(|c| r.y >= c.y - 0.5 && r.y + r.h <= c.y + c.h + 0.5);
                let Some(c) = card else { continue };
                prop_assert!(r.x - c.x >= s.xl - 0.5 && (c.x + c.w) - (r.x + r.w) >= s.xl - 0.5,
                    "{:?}: row {:?} within {} of its card {:?}", app.system.page, row.name, s.xl, c);
            }
            for mark in &l.marks {
                let (x, y) = mark.dot;
                let card = l.cards.iter().find(|c| y >= c.y && y <= c.y + c.h);
                prop_assert!(card.is_some_and(|c| x - c.x >= s.sm - 0.5 && c.x + c.w - x >= s.sm - 0.5),
                    "{:?}: a dot at {:?} by the rim", app.system.page, mark.dot);
            }
        }
    }
}

/// What scrolls inside a frame.
mod scroll {
    use super::config;
    use super::view::{app, at};
    use glint_app::app::{Msg, Tab};
    use glint_app::system::Page;
    use glint_app::view::{Layout, view};
    use glint_core::tokens::Theme;
    use glint_ui::scene::Item;
    use glint_ui::text::Fonts;
    use proptest::prelude::*;

    proptest! {
        #![proptest_config(config(48))]

        /// 7d6a10d: a panel that does not fit scrolls, and what crosses its edges is
        /// not drawn: a control is whole or gone. On every System page too long for
        /// the window, at any size and after any scroll, no words and no fill of a control
        /// straddle the top or the bottom of the view they scroll in.
        #[test]
        fn what_scrolls_is_whole_or_not_drawn(
            page in any::<prop::sample::Index>(),
            grow in (0.0f64..0.3, 0.0f64..0.15),
            scroll in prop::collection::vec(-300.0f64..900.0, 1..4),
        ) {
            let (mut app, tokens) = app();
            app.tab = Tab::System;
            let [w, h] = tokens.layout.window_min;
            let size = (w * (1.0 + grow.0), h * (1.0 + grow.1));
            // The pages too long for the window, which scroll.
            let long: Vec<Page> = Page::ALL
                .into_iter()
                .filter(|p| {
                    app.system.page = *p;
                    let l = Layout::new(&app, size, &tokens).system;
                    l.content > l.view.h
                })
                .collect();
            prop_assert!(!long.is_empty(), "no page scrolls at {:?}", size);
            app.system.page = long[page.index(long.len())];
            let mut ms = 100;
            for dy in scroll {
                ms += 300;
                let layout = Layout::new(&app, size, &tokens);
                let v = layout.system.view;
                app.update(Msg::Pointer(v.x + v.w / 2.0, v.y + v.h / 2.0), at(ms), &layout, &tokens);
                app.update(Msg::Scroll(dy), at(ms), &layout, &tokens);
            }
            let layout = Layout::new(&app, size, &tokens);
            let v = layout.system.view;
            let mut fonts = Fonts::embedded();
            let scene = view(&app, &layout, at(ms + 5_000), &tokens, Theme::Dark, 1.0, &mut fonts);
            for item in &scene.items {
                if !matches!(item, Item::Text { .. } | Item::Fill { .. }) {
                    continue;
                }
                let b = item.bounds();
                let cx = b.x + b.w / 2.0;
                if cx < v.x || cx > v.x + v.w {
                    continue;
                }
                for edge in [v.y, v.y + v.h] {
                    prop_assert!(!(b.y < edge - 0.5 && b.y + b.h > edge + 0.5), "{} straddles {} on {:?}: {:?}", item.id(), edge, app.system.page, b);
                }
            }
        }
    }
}

/// what leaves animates. Studio's sources chosen, let go and chosen again
/// at any times: the lens and the selected source's box, drawn every frame at
/// 360 Hz, never jump by more than the fastest spring travels in a frame (with room
/// for two of them crossing), so nothing snaps in or out and a change of mind turns
/// them from where they are; and at rest nothing is left going.
mod presence {
    use super::config;
    use super::view::{app, at};
    use glint_app::app::{App, Msg};
    use glint_app::view::{Layout, view};
    use glint_core::clock::Timestamp;
    use glint_core::tokens::{SpringName, Theme, Tokens};
    use glint_ui::motion::spring::solve;
    use glint_ui::scene::Item;
    use glint_ui::text::Fonts;
    use proptest::prelude::*;

    const SIZE: (f64, f64) = (1344.0, 840.0);
    /// One frame at 360 Hz, in nanoseconds.
    const FRAME: u64 = 1_000_000_000 / 360;

    /// The most a level moves in a frame: the fastest spring's top speed from rest
    /// to a unit step, twice over (a retarget keeps its speed), for two things at
    /// once.
    fn step_bound(tokens: &Tokens) -> f64 {
        let fastest = [
            SpringName::Snappy,
            SpringName::Brisk,
            SpringName::Smooth,
            SpringName::Firm,
        ]
        .into_iter()
        .map(|n| tokens.spring(n))
        .map(|p| {
            (0..400)
                .map(|i| solve(p, -1.0, 0.0, f64::from(i) * 1e-3).1.abs())
                .fold(0.0, f64::max)
        })
        .fold(0.0, f64::max);
        2.0 * 2.0 * fastest / 360.0
    }

    /// How much of the lens and of the box is drawn: the sum of each one's light.
    fn shown(app: &App, tokens: &Tokens, fonts: &mut Fonts, now: Timestamp) -> (f64, f64) {
        let layout = Layout::new(app, SIZE, tokens);
        let scene = view(app, &layout, now, tokens, Theme::Dark, 1.0, fonts);
        let sum = |id: &str| -> f64 {
            scene
                .items
                .iter()
                .filter(|i| i.id() == id && matches!(i, Item::Glass { .. } | Item::Fill { .. }))
                .map(Item::opacity)
                .sum()
        };
        (sum("lens"), sum("selection"))
    }

    proptest! {
        #![proptest_config(config(10))]

        #[test]
        fn what_comes_and_goes_moves_continuously_and_is_gone_at_rest(
            ops in prop::collection::vec((prop::option::of(0usize..2), 5u64..160), 1..7),
        ) {
            let (mut app, tokens) = app();
            prop_assert!(app.studio.profile.sources().len() >= 2);
            let mut fonts = Fonts::embedded();
            let bound = step_bound(&tokens);
            let start = 1_000u64;
            let mut events = Vec::new();
            let mut ms = start;
            for (pick, wait) in ops {
                ms += wait;
                events.push((ms, pick));
            }
            let end = ms + 400;
            let mut next = 0;
            let mut last: Option<(f64, f64)> = None;
            let mut t = start * 1_000_000;
            while t <= end * 1_000_000 {
                let now = Timestamp::from_nanos(t);
                while next < events.len() && events[next].0 * 1_000_000 <= t {
                    app.studio.selected = events[next].1;
                    let layout = Layout::new(&app, SIZE, &tokens);
                    app.update(Msg::Pointer(1.0, 1.0), now, &layout, &tokens);
                    next += 1;
                }
                app.frame(now, &tokens);
                let (lens, mark) = shown(&app, &tokens, &mut fonts, now);
                if let Some((l0, m0)) = last {
                    prop_assert!((lens - l0).abs() <= bound, "lens jumped {} at {} ns", lens - l0, t);
                    prop_assert!((mark - m0).abs() <= bound, "box jumped {} at {} ns", mark - m0, t);
                }
                last = Some((lens, mark));
                t += FRAME;
            }
            let rest = at(end + 2_000);
            app.frame(rest, &tokens);
            prop_assert!(!app.presence.moving(rest, &tokens), "still going at rest");
            let (lens, mark) = shown(&app, &tokens, &mut fonts, rest);
            let chosen = f64::from(u8::from(app.studio.selected.is_some()));
            prop_assert!((lens - chosen).abs() < 1e-6 && (mark - chosen).abs() < 1e-6, "{} {}", lens, mark);
        }

        /// the editor's drag readout, pressed on the ruler and let go at
        /// any times, comes and goes without a jump and at rest is whole while held
        /// and gone once let go.
        #[test]
        fn the_ruler_s_readout_moves_continuously_and_is_gone_at_rest(
            ops in prop::collection::vec((any::<bool>(), 5u64..160), 1..7),
        ) {
            let (mut app, tokens) = super::view::editing("mic");
            let ruler = Layout::new(&app, SIZE, &tokens)
                .clips
                .player
                .expect("player")
                .ruler;
            let (x, y) = ruler.center();
            let mut fonts = Fonts::embedded();
            let bound = step_bound(&tokens);
            let readout = |app: &App, fonts: &mut Fonts, now: Timestamp| -> f64 {
                let layout = Layout::new(app, SIZE, &tokens);
                view(app, &layout, now, &tokens, Theme::Dark, 1.0, fonts)
                    .items
                    .iter()
                    .filter(|i| i.id() == "readout" && matches!(i, Item::Fill { .. }))
                    .map(Item::opacity)
                    .sum()
            };
            let start = 1_000u64;
            let layout = Layout::new(&app, SIZE, &tokens);
            app.update(Msg::Pointer(x, y), at(start), &layout, &tokens);
            let mut events = Vec::new();
            let mut ms = start;
            for (press, wait) in ops {
                ms += wait;
                events.push((ms, press));
            }
            let end = ms + 400;
            let mut next = 0;
            let mut held = false;
            let mut last: Option<f64> = None;
            let mut t = start * 1_000_000;
            while t <= end * 1_000_000 {
                let now = Timestamp::from_nanos(t);
                while next < events.len() && events[next].0 * 1_000_000 <= t {
                    let press = events[next].1;
                    if press != held {
                        let msg = if press { Msg::Press } else { Msg::Release };
                        let layout = Layout::new(&app, SIZE, &tokens);
                        app.update(msg, now, &layout, &tokens);
                        held = press;
                    }
                    next += 1;
                }
                app.frame(now, &tokens);
                let shown = readout(&app, &mut fonts, now);
                if let Some(before) = last {
                    prop_assert!((shown - before).abs() <= bound, "it jumped {} at {} ns", shown - before, t);
                }
                last = Some(shown);
                t += FRAME;
            }
            let rest = at(end + 2_000);
            app.frame(rest, &tokens);
            prop_assert!(!app.presence.moving(rest, &tokens), "still going at rest");
            let shown = readout(&app, &mut fonts, rest);
            prop_assert!((shown - f64::from(u8::from(held))).abs() < 1e-6, "{}", shown);
        }
    }
}

/// What the user does, with the service, its answers, the library and the GPU coming
/// and going in between, in any order: nothing panics, and each change goes to what it
/// was made on.
mod between {
    use super::config;
    use super::view::{at, editing, library};
    use glint_app::app::{App, Cmd, Key, Mods, Msg, Tab};
    use glint_app::clips::Field;
    use glint_app::editor::Loaded;
    use glint_app::view::{Layout, view};
    use glint_core::hotkey::Key as Other;
    use glint_core::ipc::{
        ExportState, ExportStatus, Failure, Image, Preview, Request, Response, Status, Target,
    };
    use glint_core::library::{ClipEdit, Index};
    use glint_core::profiles::{Profile, Profiles};
    use glint_core::scene::{Kind, Source};
    use glint_core::tokens::{Theme, Tokens};
    use glint_ui::text::Fonts;
    use proptest::prelude::*;

    const SIZE: (f64, f64) = (1344.0, 840.0);
    const GAMES: [&str; 3] = ["RobloxPlayerBeta.exe", "Halo.exe", "New.exe"];

    /// One thing that happens.
    #[derive(Clone, Debug)]
    enum Act {
        /// The pointer goes to the control so far along the keyboard's order.
        To(f64),
        /// Or to any place.
        At(f64, f64),
        Say(Msg),
        /// What is captured: none, the desktop, or a game.
        Captured(Option<Option<usize>>),
        /// The service's copy of the profiles, a scene stepped or not.
        Profiles(bool),
        /// The library, as it is, without the clip chosen or with none.
        Library(u8),
        /// The open clip's file is read, whole or not.
        Loaded(bool),
        /// The last edits sent are kept, or not.
        Saved(bool),
        Export(u8),
        Wait(u64),
    }

    fn key() -> impl Strategy<Value = Act> {
        let plain = prop::sample::select(vec![
            Key::Tab,
            Key::Left,
            Key::Right,
            Key::Up,
            Key::Down,
            Key::Enter,
            Key::Escape,
            Key::Delete,
            Key::Backspace,
            Key::Space,
            Key::Menu,
            Key::F(2),
            Key::F(11),
            Key::Other(Other::End),
            Key::Letter('C'),
            Key::Letter('T'),
            Key::Letter('F'),
            Key::Letter('R'),
        ]);
        let ctrl = prop::sample::select(vec![
            Key::Digit(1),
            Key::Digit(2),
            Key::Digit(3),
            Key::Letter('Z'),
            Key::Letter('Y'),
            Key::Letter('K'),
            Key::Letter('E'),
            Key::Letter('T'),
            Key::Letter('D'),
            Key::Up,
        ]);
        let held = Mods {
            ctrl: true,
            ..Mods::default()
        };
        prop_oneof![
            3 => plain.prop_map(|k| Act::Say(Msg::Key(k, Mods::default()))),
            2 => ctrl.prop_map(move |k| Act::Say(Msg::Key(k, held))),
        ]
    }

    fn act() -> impl Strategy<Value = Act> {
        let say = |msg: Msg| Act::Say(msg);
        prop_oneof![
            6 => (0.0f64..1.0).prop_map(Act::To),
            2 => (0.0..SIZE.0, 0.0..SIZE.1).prop_map(|(x, y)| Act::At(x, y)),
            6 => Just(say(Msg::Press)),
            5 => Just(say(Msg::Release)),
            2 => Just(say(Msg::Context)),
            9 => key(),
            4 => prop::sample::select(vec!["a", "7", "Ace"])
                .prop_map(move |t| Act::Say(Msg::Text(t.into()))),
            3 => prop::option::of(prop::option::of(0..GAMES.len())).prop_map(Act::Captured),
            2 => any::<bool>().prop_map(Act::Profiles),
            2 => (0u8..3).prop_map(Act::Library),
            2 => any::<bool>().prop_map(Act::Loaded),
            1 => any::<bool>().prop_map(Act::Saved),
            2 => (0u8..5).prop_map(Act::Export),
            1 => any::<bool>().prop_map(|up| Act::Say(Msg::Connected(up))),
            1 => prop::sample::select(vec![Msg::GpuGone, Msg::GpuBack, Msg::Closing])
                .prop_map(Act::Say),
            1 => any::<bool>().prop_map(|on| Act::Say(Msg::Focused(on))),
            1 => Just(say(Msg::Show(Tab::Clips))),
            1 => (-300.0f64..300.0).prop_map(|dy| Act::Say(Msg::Wheel(dy))),
            1 => Just(say(Msg::Preview(Box::new(picture())))),
            4 => prop::sample::select(vec![16u64, 300, 4_000]).prop_map(Act::Wait),
        ]
    }

    fn picture() -> Preview {
        let image = Image {
            width: 8,
            height: 4,
            bgra: vec![9; 128],
        };
        Preview {
            game: Some(image.clone()),
            webcam: Some(image),
            captures: Vec::new(),
        }
    }

    /// Layouts told apart by their sources, the first with a scene more.
    fn profiles() -> Profiles {
        let mut out = Profiles::default();
        for (n, exe) in std::iter::once("").chain(GAMES).enumerate() {
            let mut profile = Profile {
                exe: exe.into(),
                ..Profile::default()
            };
            for i in 0..n {
                let mut text = Source::default();
                (text.kind, text.text.words) = (Kind::Text, format!("{exe} {i}"));
                profile.sources_mut().push(text);
            }
            if n < 2 {
                let mut other = profile.scenes[0].clone();
                other.id = 7;
                other.sources.pop();
                profile.scenes.push(other);
            }
            out.set(profile);
            if !exe.is_empty() {
                out.saw(exe, exe);
            }
        }
        out
    }

    /// The app, and what the service and the disk would say next.
    struct World {
        app: App,
        tokens: Tokens,
        whole: Index,
        served: Profiles,
        captured: Option<Option<usize>>,
        export: Option<ExportStatus>,
        sent: Option<String>,
        /// The edits each clip was last sent.
        made: std::collections::BTreeMap<String, glint_core::edits::EditList>,
        ms: u64,
    }

    impl World {
        fn status(&self) -> Msg {
            Msg::Status(Box::new(Status {
                target: self.captured.map(|game| Target {
                    name: game.map_or("Desktop", |g| GAMES[g]).into(),
                    exe: game.map_or("", |g| GAMES[g]).into(),
                    pid: 1,
                }),
                export: self.export.clone(),
                uptime_ms: self.ms,
                ..Status::default()
            }))
        }

        /// The messages `act` comes to.
        fn messages(&mut self, act: &Act) -> Vec<Msg> {
            match act {
                Act::To(along) => {
                    let order = Layout::new(&self.app, SIZE, &self.tokens).order;
                    let i = (along * order.len() as f64) as usize;
                    order
                        .get(i)
                        .map(|(r, _)| Msg::Pointer(r.center().0, r.center().1))
                        .into_iter()
                        .collect()
                }
                Act::At(x, y) => vec![Msg::Pointer(*x, *y)],
                Act::Say(msg) => vec![msg.clone()],
                Act::Captured(what) => {
                    self.captured = *what;
                    vec![self.status()]
                }
                Act::Profiles(stepped) => {
                    if *stepped {
                        let exe = self.app.editing_exe();
                        let mut p = self.served.for_exe(&exe).into_owned();
                        if let Some(id) = p.scenes.iter().map(|s| s.id).find(|id| *id != p.scene) {
                            p.scene = id;
                            self.served.set(p);
                        }
                    }
                    vec![Msg::Profiles(Box::new(self.served.clone()))]
                }
                Act::Library(which) => {
                    let mut index = self.whole.clone();
                    match which {
                        0 => {}
                        1 => index
                            .entries
                            .retain(|e| Some(&e.id) != self.app.clips.selected.as_ref()),
                        _ => index.entries.clear(),
                    }
                    vec![Msg::Library(Box::new(index))]
                }
                Act::Loaded(read) => {
                    let Some(e) = &self.app.editor else {
                        return Vec::new();
                    };
                    vec![Msg::EditorLoaded(Box::new(Loaded {
                        id: e.id.clone(),
                        edits: read.then_some(None).ok_or_else(|| "damaged".into()),
                        peaks: None,
                        webcam: Some((640, 480)),
                        measured: None,
                    }))]
                }
                Act::Saved(saved) => {
                    let sent = self.sent.take().into_iter();
                    sent.map(|id| Msg::EditsSaved { id, saved: *saved })
                        .collect()
                }
                Act::Export(how) => {
                    let Some(e) = &self.app.editor else {
                        return Vec::new();
                    };
                    let clip = e.id.clone();
                    let job = self.export.as_ref().map_or(0, |x| x.job);
                    let state = match how {
                        0 => ExportState::Running(0.5),
                        1 => ExportState::Done("Exports/x.mp4".into()),
                        2 => ExportState::Failed(Failure::DiskFull),
                        3 => {
                            self.export = None;
                            return vec![self.status()];
                        }
                        _ => {
                            let refused = Response::Failed(Failure::Busy);
                            return vec![Msg::ExportAnswer(clip, refused)];
                        }
                    };
                    self.export = Some(ExportStatus {
                        job: job + u64::from(*how == 0),
                        clip,
                        state,
                        preset: String::new(),
                        attempt: 0,
                    });
                    vec![self.status()]
                }
                Act::Wait(ms) => {
                    self.ms += ms;
                    Vec::new()
                }
            }
        }

        /// Hands the app `msg`, and says where what it changed went.
        fn hand(&mut self, msg: Msg) -> Result<(), TestCaseError> {
            let exe = self.app.studio.profile.exe.clone();
            let open = self.app.editor.as_ref().map(|e| e.id.clone());
            let named = |app: &App| {
                matches!(app.clips.field, Some(Field::Title | Field::Tag))
                    .then(|| app.clips.titled())
                    .flatten()
            };
            let naming = named(&self.app);
            let layout = Layout::new(&self.app, SIZE, &self.tokens);
            let told = format!("{msg:?}");
            let away = matches!(msg, Msg::Focused(false));
            let cmds = self.app.update(msg, at(self.ms), &layout, &self.tokens);
            for cmd in &cmds {
                let Cmd::Ask(request) = cmd else { continue };
                if let Request::SetProfile(p) = request {
                    prop_assert_eq!(&p.exe, &exe, "a layout's change, on {}", told);
                }
                if let Request::SaveEdits { id, edits } = request {
                    // Refused before, they are sent again, to their own clip.
                    let again = self.made.insert(id.clone(), (**edits).clone());
                    if again.as_ref() != Some(&**edits) {
                        prop_assert_eq!(Some(id), open.as_ref(), "a clip's edits");
                    }
                    self.sent = Some(id.clone());
                }
                if let Request::EditClip { id, edit } = request
                    && matches!(edit, ClipEdit::Title(_))
                {
                    prop_assert_eq!(Some(id), naming.as_ref(), "a clip's name");
                }
            }
            let studio = &self.app.studio;
            let held = studio.dragging() || studio.lifting();
            prop_assert!(!held || self.app.tab == Tab::Studio, "dragged out of sight");
            let held = self.app.editor.as_ref().is_some_and(|e| e.drag.is_some());
            prop_assert!(!held || self.app.tab == Tab::Clips, "dragged out of sight");
            let held = held || studio.dragging() || studio.lifting();
            prop_assert!(!(held && away), "dragged behind another window");
            let sources = self.app.studio.profile.sources().len();
            prop_assert!(self.app.studio.selected.is_none_or(|i| i < sources));
            if let Some(typed) = &self.app.words {
                let source = self.app.studio.profile.sources().get(typed.index);
                prop_assert!(source.is_some_and(|s| s.kind == Kind::Text));
            }
            if matches!(self.app.clips.field, Some(Field::Title | Field::Tag)) {
                let clip = named(&self.app);
                prop_assert!(clip.is_some_and(|id| self.app.clips.entry(&id).is_some()));
            }
            Ok(())
        }
    }

    fn walk(mut world: World, acts: &[Act]) -> Result<(), TestCaseError> {
        let mut fonts = Fonts::embedded();
        world.hand(Msg::Profiles(Box::new(profiles())))?;
        for act in acts {
            for msg in world.messages(act) {
                world.hand(msg)?;
            }
            world.ms += 7;
            let now = at(world.ms);
            world.app.frame(now, &world.tokens);
            let layout = Layout::new(&world.app, SIZE, &world.tokens);
            world.app.pan_held(now, &layout, &world.tokens);
            let layout = Layout::new(&world.app, SIZE, &world.tokens);
            let _ = view(
                &world.app,
                &layout,
                now,
                &world.tokens,
                Theme::Dark,
                1.0,
                &mut fonts,
            );
        }
        Ok(())
    }

    fn world((app, tokens): (App, Tokens)) -> World {
        World {
            whole: app.clips.index.clone(),
            app,
            tokens,
            served: profiles(),
            captured: Some(Some(0)),
            export: None,
            sent: None,
            made: std::collections::BTreeMap::new(),
            ms: 10_000,
        }
    }

    proptest! {
        #![proptest_config(config(CASES))]

        #[test]
        fn each_change_goes_to_what_it_was_made_on(
            open in any::<bool>(),
            acts in prop::collection::vec(act(), 1..120),
        ) {
            let start = if open { editing("Mic") } else { library("Mic") };
            walk(world(start), &acts)?;
        }
    }

    const CASES: u32 = 150;
}
