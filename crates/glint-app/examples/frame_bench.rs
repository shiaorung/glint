//! Dev timing, CPU only: what one frame costs the app before the GPU sees it, the
//! shell's own steps (`App::frame`, `Layout::new`, `view`, `Touch::keep`,
//! `App::animating`, `present::stands`) on each page, at rest and mid-motion, with a
//! small and a large library, on the fake clock. No window, no GPU, no files. Not
//! shipped.
//!
//! `cargo run --release -p glint-app --example frame_bench [iterations]`

#![expect(clippy::print_stdout, reason = "a dev tool reporting to its terminal")]

use std::sync::Arc;
use std::time::Instant;

use glint_app::app::{App, Msg, Tab};
use glint_app::system::Page;
use glint_app::view::{Layout, view};
use glint_core::clock::Timestamp;
use glint_core::ipc::{BufferStatus, Status, Target};
use glint_core::library::{Entry, Index};
use glint_core::profiles::Profiles;
use glint_core::tokens::{Theme, Tokens};
use glint_ui::scene::Picture;
use glint_ui::text::Fonts;

const SIZE: (f64, f64) = (1344.0, 840.0);

fn ms(n: u64) -> Timestamp {
    Timestamp::from_nanos(n * 1_000_000)
}

fn picture(key: u64, w: u32, h: u32) -> Picture {
    let bgra: Vec<u8> = (0..w * h)
        .flat_map(|i| [(i % 251) as u8, (i % 113) as u8, (i % 61) as u8, 255])
        .collect();
    Picture {
        key,
        width: w,
        height: h,
        bgra: Arc::from(bgra),
    }
}

fn base() -> App {
    let status = Status {
        target: Some(Target {
            name: "Roblox".into(),
            exe: "RobloxPlayerBeta.exe".into(),
            pid: 1,
        }),
        buffer: BufferStatus {
            span_ms: 74_000,
            max_seconds: 120,
            ..BufferStatus::default()
        },
        ..Status::default()
    };
    let mut app = App::new(
        Some(status),
        Some(Profiles::default()),
        false,
        Timestamp::ZERO,
    );
    let tokens = Tokens::builtin();
    let layout = Layout::new(&app, SIZE, &tokens);
    app.update(
        Msg::Reference("RobloxPlayerBeta.exe".into(), Some(picture(7, 320, 180))),
        Timestamp::ZERO,
        &layout,
        &tokens,
    );
    app
}

/// A library of `n` clips over three games and many days, each with a thumbnail.
fn library(app: &mut App, n: usize) {
    use glint_core::config::TrackRole;
    use glint_core::library::Track;
    let mut index = Index::new("C:/Users/me/Videos/Glint");
    let games = ["Roblox", "Halo Infinite", "Minecraft"];
    let thumb = picture(100, 160, 90);
    for i in 0..n {
        let game = games[i % games.len()];
        let day = format!("2026-11-{:02}", 30 - (i / 20) % 30);
        let id = format!("Clips/{game}/{day}_{:02}-{:02}-00.mp4", i % 24, i % 60);
        index.entries.push(Entry {
            id: id.clone(),
            game: game.into(),
            started_unix_ms: 1_796_000_000_000 - i as i64 * 3_600_000,
            started_local: format!("{day}T{:02}:{:02}:00", i % 24, i % 60),
            duration_ms: 30_000 + (i as u64 % 9) * 7_000,
            width: 2560,
            height: 1440,
            fps: 60,
            tracks: vec![Track {
                role: TrackRole::Game,
                name: game.into(),
                derived: false,
            }],
            thumbnail: Some(format!("{id}.thumb.png")),
            favorite: i % 7 == 0,
            title: if i % 5 == 0 {
                format!("Clip {i}")
            } else {
                String::new()
            },
            ..Entry::default()
        });
    }
    index.sort();
    for e in &index.entries {
        if let Some(path) = e.thumbnail.clone() {
            app.clips.thumbs.insert(path, Some(thumb.clone()));
        }
    }
    app.clips.index = index;
    app.clips.fresh = true;
    app.clips.today = ("2026-11-30".into(), "2026-11-29".into());
}

/// The library's first clip open in the editor, as the app has it once the clip's
/// companions are read: three tracks with waveform peaks, a filmstrip picture a
/// second, cut into three pieces with the second selected and a marker, the
/// playhead at 12 s.
fn editing(app: &mut App) {
    use glint_core::config::TrackRole;
    use glint_core::library::Track;
    app.tab = Tab::Clips;
    library(app, 6);
    let mut entry = app.clips.index.entries[0].clone();
    entry.tracks = [
        (TrackRole::Game, "Roblox"),
        (TrackRole::Mic, "Microphone"),
        (TrackRole::App, "Discord"),
    ]
    .into_iter()
    .map(|(role, name)| Track {
        role,
        name: name.into(),
        derived: false,
    })
    .collect();
    app.clips.index.entries[0] = entry.clone();
    app.clips.open(
        &entry.id,
        glint_ui::scene::Rect::new(0.0, 0.0, 10.0, 10.0),
        false,
        Timestamp::ZERO,
    );
    let mut e = glint_app::editor::Editor::new(&entry);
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
                    .map(|k| ((k * 7 + i as u64 * 13) % 40 * 1_500) as u16)
                    .collect();
                (t.role, peaks)
            })
            .collect(),
    });
    e.film = (0..entry.duration_ms / 1000)
        .map(|s| (s * 1_000_000, picture(200 + s, 96, 54)))
        .collect();
    e.change(|l, g| l.razor(8_000_000, g));
    e.change(|l, g| l.razor(20_000_000, g));
    e.change(|l, g| l.toggle_marker(15_000_000, g));
    e.selected = Some(1);
    app.playback = glint_player::Playback::new(e.duration(), entry.tracks.len());
    app.playback
        .transport
        .seek(std::time::Duration::from_secs(12), Timestamp::ZERO);
    app.editor = Some(e);
}

/// A case: its name, the app as set up, and when its frame is drawn.
struct Case {
    name: String,
    app: App,
    now: Timestamp,
}

/// Studio at rest, its sources open with their meters lit, and mid-wipe to Clips.
fn studio_cases(tokens: &Tokens, later: Timestamp) -> Vec<Case> {
    let mut out = Vec::new();
    let mut studio = base();
    studio.studio.selected = Some(1);
    out.push(Case {
        name: "studio rest".into(),
        app: studio.clone(),
        now: later,
    });
    // Its sources open: the list's rows, their meters lit, the lens on the canvas.
    let mut open = studio.clone();
    open.config.window.hidden.clear();
    let layout = Layout::new(&open, SIZE, tokens);
    let level = |source: &str, peak: f32, rms: f32| glint_core::ipc::SourceLevel {
        source: source.into(),
        level: glint_core::mixer::Level {
            peak: [peak; 2],
            rms: [rms; 2],
        },
    };
    let levels = vec![level("game", 0.7, 0.25), level("mic", 0.3, 0.1)];
    open.update(Msg::Levels(levels), later, &layout, tokens);
    out.push(Case {
        name: "studio open".into(),
        app: open,
        now: later,
    });
    // Mid-motion: the tab wipe from Studio to Clips, 40 ms in.
    let mut wiping = studio;
    let layout = Layout::new(&wiping, SIZE, tokens);
    wiping.update(
        Msg::Key(
            glint_app::app::Key::Digit(2),
            glint_app::app::Mods {
                ctrl: true,
                ..Default::default()
            },
        ),
        later,
        &layout,
        tokens,
    );
    out.push(Case {
        name: "studio->clips wipe".into(),
        app: wiping,
        now: ms(60_040),
    });
    out
}

fn cases() -> Vec<Case> {
    let tokens = Tokens::builtin();
    let later = ms(60_000);
    let mut out = studio_cases(&tokens, later);
    for n in [6, 500] {
        let mut clips = base();
        clips.tab = Tab::Clips;
        library(&mut clips, n);
        out.push(Case {
            name: format!("clips {n} rest"),
            app: clips.clone(),
            now: later,
        });
        // Mid-motion: the hand on a card, 30 ms after it came.
        let layout = Layout::new(&clips, SIZE, &tokens);
        let (x, y) = layout
            .clips
            .spots
            .first()
            .map_or((SIZE.0 / 2.0, SIZE.1 / 2.0), |s| s.rect.center());
        clips.update(Msg::Pointer(x, y), later, &layout, &tokens);
        out.push(Case {
            name: format!("clips {n} hover"),
            app: clips,
            now: ms(60_030),
        });
    }
    // The editor at rest, then its export panel 40 ms into opening.
    let mut editor = base();
    editing(&mut editor);
    out.push(Case {
        name: "editor rest".into(),
        app: editor.clone(),
        now: later,
    });
    let layout = Layout::new(&editor, SIZE, &tokens);
    let button = layout
        .clips
        .player
        .as_ref()
        .map_or((SIZE.0 / 2.0, SIZE.1 / 2.0), |p| p.export_button.center());
    editor.update(Msg::Pointer(button.0, button.1), later, &layout, &tokens);
    let layout = Layout::new(&editor, SIZE, &tokens);
    editor.update(Msg::Press, later, &layout, &tokens);
    let layout = Layout::new(&editor, SIZE, &tokens);
    editor.update(Msg::Release, later, &layout, &tokens);
    out.push(Case {
        name: "editor panel opening".into(),
        app: editor,
        now: ms(60_040),
    });
    for page in [
        Page::General,
        Page::Video,
        Page::Encoder,
        Page::Audio,
        Page::Overlay,
        Page::Performance,
    ] {
        let mut system = base();
        system.tab = Tab::System;
        system.system.page = page;
        out.push(Case {
            name: format!("system {page:?}"),
            app: system,
            now: later,
        });
    }
    out
}

/// Median of `xs`, µs.
fn median(xs: &mut [f64]) -> f64 {
    xs.sort_by(f64::total_cmp);
    xs[xs.len() / 2]
}

fn main() {
    let iterations: usize = std::env::args()
        .nth(1)
        .and_then(|s| s.parse().ok())
        .unwrap_or(200);
    let tokens = Tokens::builtin();
    let mut fonts = Fonts::embedded();
    println!(
        "{:<22} {:>9} {:>9} {:>9} {:>9} {:>9} {:>9}   items",
        "case (median us)", "frame", "layout", "view", "keep", "anim", "total"
    );
    for case in cases() {
        let mut steps = [const { Vec::new() }; 5];
        let mut totals = Vec::new();
        let mut items = 0;
        let mut shown = None;
        // One app drawn again and again at the same instant, as the shell keeps its
        // own; a few frames first, so what it keeps between frames is warm.
        let mut app = case.app;
        for i in 0..iterations + 5 {
            let t0 = Instant::now();
            let cmds = app.frame(case.now, &tokens);
            let t1 = Instant::now();
            let layout = Layout::new(&app, SIZE, &tokens);
            let t2 = Instant::now();
            let scene = view(
                &app,
                &layout,
                case.now,
                &tokens,
                Theme::Dark,
                1.0,
                &mut fonts,
            );
            let t3 = Instant::now();
            app.touch
                .keep(&scene.items, layout.regions(), app.hover, case.now, &tokens);
            let t4 = Instant::now();
            let animating = app.animating(&tokens, case.now);
            let stands = glint_app::present::stands(shown.as_ref(), &scene, animating, false);
            let t5 = Instant::now();
            std::hint::black_box((cmds, stands));
            items = scene.items.len();
            shown = Some(scene);
            if i >= 5 {
                let us = |a: Instant, b: Instant| (b - a).as_secs_f64() * 1e6;
                for (k, (a, b)) in [(t0, t1), (t1, t2), (t2, t3), (t3, t4), (t4, t5)]
                    .into_iter()
                    .enumerate()
                {
                    steps[k].push(us(a, b));
                }
                totals.push(us(t0, t5));
            }
        }
        let [a, b, c, d, e] = steps.map(|mut s| median(&mut s));
        println!(
            "{:<22} {a:>9.1} {b:>9.1} {c:>9.1} {d:>9.1} {e:>9.1} {:>9.1}   {items}",
            case.name,
            median(&mut totals)
        );
    }
    // One run shaped, as the view shapes each text it draws or measures.
    let mut runs = Vec::new();
    for _ in 0..iterations {
        let t0 = Instant::now();
        let run = fonts.layout(
            "Halo Infinite",
            13.0,
            glint_ui::text::Weight::Medium,
            1.4,
            1.0,
        );
        runs.push((Instant::now() - t0).as_secs_f64() * 1e6);
        std::hint::black_box(run);
    }
    println!("one text run shaped: {:.1} us", median(&mut runs));
    // The pointer moving over Clips' grid, card to card: one event, as the shell
    // handles it (the layout it was laid out with, then the update).
    for n in [6, 500] {
        let mut app = base();
        app.tab = Tab::Clips;
        library(&mut app, n);
        let layout = Layout::new(&app, SIZE, &tokens);
        let spots: Vec<(f64, f64)> = layout.clips.spots.iter().map(|s| s.rect.center()).collect();
        let mut events = Vec::new();
        for i in 0..iterations {
            let (x, y) = spots[i % spots.len().max(1)];
            let now = ms(60_000 + i as u64 * 8);
            let t0 = Instant::now();
            let layout = Layout::new(&app, SIZE, &tokens);
            let cmds = app.update(Msg::Pointer(x, y), now, &layout, &tokens);
            events.push((Instant::now() - t0).as_secs_f64() * 1e6);
            std::hint::black_box(cmds);
        }
        println!("pointer event, clips {n}: {:.1} us", median(&mut events));
        arranged(&app, n, iterations);
    }
}

/// The library's arrangement for `app`'s `n` clips: kept from the frame before,
/// and made again from nothing, as a change to the library, query or order does.
fn arranged(app: &App, n: usize, iterations: usize) {
    let mut grouped = Vec::new();
    for _ in 0..iterations {
        let t0 = Instant::now();
        std::hint::black_box(app.clips.sections());
        grouped.push((Instant::now() - t0).as_secs_f64() * 1e6);
    }
    println!(
        "library arranged (kept), clips {n}: {:.1} us",
        median(&mut grouped)
    );
    // Made again from nothing, as a change to the library, query or order does.
    let mut made = Vec::new();
    for _ in 0..iterations {
        let t0 = Instant::now();
        std::hint::black_box(glint_core::library::arrange(
            &app.clips.index.entries,
            &app.clips.query,
            &app.clips.prefs,
            &|entry| &entry.game,
        ));
        made.push((Instant::now() - t0).as_secs_f64() * 1e6);
    }
    println!(
        "library arranged (made), clips {n}: {:.1} us",
        median(&mut made)
    );
}
