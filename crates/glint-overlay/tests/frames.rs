//! Overlay filmstrips, drawn on the CPU exactly as the window draws
//! them, on a clear layer laid over a stand-in game backdrop as the system lays the
//! window over the game, and compared with `design/screens/overlay-*.png`. The catch
//! is drawn over a dark frame and a bright one: it must read on both. An
//! intended change: `GLINT_BLESS_SCREENS=1`, look, commit.

use std::path::PathBuf;
use std::sync::Arc;

use glint_core::clock::Timestamp;
use glint_core::config::{Corner, Overlay};
use glint_core::events::{Hud, OverlayEvent};
use glint_core::ipc::Failure;
use glint_core::tokens::{Theme, Tokens};
use glint_overlay::board::{Board, stage};
use glint_overlay::tray::{self, Menu};
use glint_ui::scene::Picture;
use glint_ui::sheet::raster::draw_items_with_text;
use glint_ui::text::Fonts;
use tiny_skia::{Color, Pixmap, PixmapPaint, Transform};

const CHANNEL_TOLERANCE: u8 = 2;
const PIXEL_SHARE: f64 = 0.001;

fn at(ms: u64) -> Timestamp {
    Timestamp::from_nanos(ms * 1_000_000)
}

fn golden_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../design/screens")
}

fn thumbnail() -> Picture {
    let (w, h) = (160u32, 90u32);
    let mut bgra = Vec::new();
    for y in 0..h {
        for x in 0..w {
            bgra.extend_from_slice(&[(120 + x / 4) as u8, (60 + y) as u8, (40 + x / 2) as u8, 255]);
        }
    }
    Picture {
        key: 3,
        width: w,
        height: h,
        bgra: Arc::from(bgra),
    }
}

/// A stand-in game frame: dark, or bright as snow under a pale sky.
#[derive(Clone, Copy)]
enum Backdrop {
    Dark,
    Bright,
}

fn backdrop(kind: Backdrop, w: u32, h: u32) -> Pixmap {
    let mut frame = Pixmap::new(w, h).expect("frame");
    match kind {
        Backdrop::Dark => frame.fill(Color::from_rgba8(38, 44, 58, 255)),
        Backdrop::Bright => {
            for (y, row) in frame
                .data_mut()
                .chunks_exact_mut(w as usize * 4)
                .enumerate()
            {
                let v = 214 + (y as u32 * 30 / h.max(1)) as u8;
                for px in row.as_chunks_mut::<4>().0 {
                    *px = [v - 6, v - 2, v.saturating_add(6), 255];
                }
            }
        }
    }
    frame
}

/// A board that saves at each of `presses`, ms, each answered `after` ms later:
/// written (a 30 s clip of Roblox), or failed for a full disk when `fail`.
fn saves(settings: &Overlay, presses: &[u64], after: u64, fail: bool) -> Board {
    let tokens = Tokens::builtin();
    let mut board = Board::new();
    for &press in presses {
        board.push(
            OverlayEvent::SavePressed {
                requested_ms: 30_000,
                held_ms: 120_000,
            },
            None,
            at(press),
            &tokens,
            settings,
            false,
        );
        let (event, picture) = if fail {
            (OverlayEvent::SaveFailed(Failure::DiskFull), None)
        } else {
            (
                OverlayEvent::Saved {
                    duration_ms: 30_000,
                    requested_ms: 30_000,
                    thumbnail: String::new(),
                    clip: String::new(),
                    game: "Roblox".into(),
                },
                Some(thumbnail()),
            )
        };
        board.push(event, picture, at(press + after), &tokens, settings, false);
    }
    board
}

/// Frames of `board` at `times`, side by side, each over a dark game-like backdrop.
fn strip(board: &Board, settings: &Overlay, times: &[u64]) -> Vec<u8> {
    strip_over(board, settings, times, Backdrop::Dark)
}

/// Frames of `board` at `times`, side by side, each over `kind` of backdrop.
fn strip_over(board: &Board, settings: &Overlay, times: &[u64], kind: Backdrop) -> Vec<u8> {
    let tokens = Tokens::builtin();
    let mut fonts = Fonts::embedded();
    let (w, h) = stage(&tokens, settings);
    let (fw, fh) = (w.ceil() as u32, h.ceil() as u32);
    let gap = 6;
    let mut sheet = Pixmap::new(times.len() as u32 * (fw + gap) - gap, fh).expect("sheet");
    for (i, t) in times.iter().enumerate() {
        let mut frame = backdrop(kind, fw, fh);
        let mut layer = Pixmap::new(fw, fh).expect("layer");
        if let Some(scene) = board.scene(at(*t), &tokens, settings, 1.0, &mut fonts) {
            draw_items_with_text(
                &mut layer,
                &scene,
                &tokens,
                Theme::Dark,
                Transform::identity(),
                &mut fonts,
            );
        }
        frame.draw_pixmap(
            0,
            0,
            layer.as_ref(),
            &PixmapPaint::default(),
            Transform::identity(),
            None,
        );
        sheet.draw_pixmap(
            (i as u32 * (fw + gap)) as i32,
            0,
            frame.as_ref(),
            &PixmapPaint::default(),
            Transform::identity(),
            None,
        );
    }
    sheet.encode_png().expect("png")
}

/// What the hand does to the tray's menu: rests on an entry, or lets a button up
/// on it; in the flyout (`true`) or the menu, by its place.
#[derive(Clone, Copy)]
enum Hand {
    Over(bool, usize),
    Up(bool, usize),
}

/// The tray's menu, opened by a hand on the taskbar near the right
/// edge of a 2560 by 1440 display at `scale`, the hand doing `script` (ms), filmed
/// at `times` over a stand-in desktop.
fn tray_strip(
    (paused, reduced, scale): (bool, bool, f64),
    script: &[(u64, Hand)],
    times: &[u64],
    kind: Backdrop,
) -> Vec<u8> {
    let tokens = Tokens::builtin();
    let mut fonts = Fonts::embedded();
    let px = |v: f64| (v * scale).round() as i32;
    let placed = tray::place(
        (px(2400.0), px(1420.0)),
        [0, 0, px(2560.0), px(1392.0)],
        scale,
        &tokens,
    );
    let mut menu = Menu::open(placed, paused, reduced, at(0), &tokens, &mut fonts);
    let [_, _, fw, fh] = menu.placed().window;
    let (fw, fh) = (fw as u32, fh as u32);
    let gap = 6;
    let mut sheet = Pixmap::new(times.len() as u32 * (fw + gap) - gap, fh).expect("sheet");
    let mut script = script.iter().peekable();
    for (i, &t) in times.iter().enumerate() {
        while let Some(&&(when, hand)) = script.peek().filter(|(when, _)| *when <= t) {
            let p = menu.placed();
            let entry = |flyout: bool, n: usize| {
                if flyout {
                    p.flyout_entry(n)
                } else {
                    p.menu_entry(n)
                }
                .expect("an entry")
            };
            match hand {
                Hand::Over(flyout, n) => {
                    let to = entry(flyout, n);
                    menu.point(Some(to), at(when), &tokens);
                }
                Hand::Up(flyout, n) => {
                    let to = entry(flyout, n);
                    menu.release(to, at(when), &tokens);
                }
            }
            script.next();
        }
        menu.tick(at(t), &tokens);
        let mut frame = backdrop(kind, fw, fh);
        let mut layer = Pixmap::new(fw, fh).expect("layer");
        draw_items_with_text(
            &mut layer,
            &menu.scene(at(t), &tokens),
            &tokens,
            Theme::Dark,
            Transform::from_scale(scale as f32, scale as f32),
            &mut fonts,
        );
        frame.draw_pixmap(
            0,
            0,
            layer.as_ref(),
            &PixmapPaint::default(),
            Transform::identity(),
            None,
        );
        sheet.draw_pixmap(
            (i as u32 * (fw + gap)) as i32,
            0,
            frame.as_ref(),
            &PixmapPaint::default(),
            Transform::identity(),
            None,
        );
    }
    sheet.encode_png().expect("png")
}

/// The tray's menu: it grows out of the hand, Clips is pressed and its flyout grows
/// out of its side, the folder is chosen and it all goes back the way it came.
fn tray_strips() -> Vec<(&'static str, Vec<u8>)> {
    let open = [(300, Hand::Over(false, 1)), (400, Hand::Up(false, 1))];
    let chosen = [
        (300, Hand::Over(false, 1)),
        (400, Hand::Up(false, 1)),
        (800, Hand::Over(true, 1)),
        (1000, Hand::Up(true, 1)),
    ];
    vec![
        (
            "tray-menu-opens",
            tray_strip(
                (false, false, 1.0),
                &open,
                &[0, 30, 60, 100, 160, 360],
                Backdrop::Dark,
            ),
        ),
        (
            "tray-menu-flyout",
            tray_strip(
                (false, false, 1.0),
                &open,
                &[420, 460, 520, 700],
                Backdrop::Dark,
            ),
        ),
        (
            "tray-menu-leaves",
            tray_strip(
                (false, false, 1.0),
                &chosen,
                &[900, 1030, 1070, 1110],
                Backdrop::Dark,
            ),
        ),
        (
            "tray-menu-bright",
            tray_strip((true, false, 1.0), &chosen, &[900], Backdrop::Bright),
        ),
        (
            "tray-menu-150",
            tray_strip((false, false, 1.5), &open, &[700], Backdrop::Dark),
        ),
        (
            "tray-menu-reduced",
            tray_strip(
                (false, true, 1.0),
                &open,
                &[30, 100, 460, 700],
                Backdrop::Dark,
            ),
        ),
    ]
}

#[expect(
    clippy::too_many_lines,
    reason = "every strip the test films, listed in one place"
)]
fn strips() -> Vec<(&'static str, Vec<u8>)> {
    let tokens = Tokens::builtin();
    let s = Overlay::default();
    let mut chips = Board::new();
    for (t, e) in [
        (
            0,
            OverlayEvent::Armed {
                game: "Roblox".into(),
            },
        ),
        (400, OverlayEvent::BufferReady { seconds: 30 }),
        (800, OverlayEvent::LowDisk { free_gb: 4 }),
        (
            1200,
            OverlayEvent::WrongTarget {
                focused: "Discord.exe".into(),
                key: "Alt+F11".into(),
            },
        ),
    ] {
        chips.push(e, None, at(t), &tokens, &s, false);
    }
    // With Convergence off, the drawer card.
    let drawer = Overlay {
        orbit: false,
        convergence: false,
        ..Overlay::default()
    };
    let saved = saves(&drawer, &[0], 700, false);
    let failed = saves(&drawer, &[0], 700, true);
    // Convergence into one card, and round the orbit.
    let card = Overlay {
        orbit: false,
        ..Overlay::default()
    };
    let converged = saves(&card, &[0], 300, false);
    let converged_failed = saves(&card, &[0], 300, true);
    let orbit = saves(&s, &[0, 1200, 2400], 300, false);
    let corner = |corner: Corner| {
        let settings = Overlay {
            corner,
            ..Overlay::default()
        };
        let mut b = saves(&settings, &[0, 1000], 300, false);
        b.push(
            OverlayEvent::MicMuted(true),
            None,
            at(1000),
            &tokens,
            &settings,
            false,
        );
        strip(&b, &settings, &[1900])
    };
    // The mini HUD in the corner, the catch and a chip stacked past it.
    let hud = Overlay {
        hud: true,
        ..Overlay::default()
    };
    let mut with_hud = Board::new();
    with_hud.hud(Some(Hud::Live), at(0), false);
    with_hud.push(
        OverlayEvent::Armed {
            game: "Roblox".into(),
        },
        None,
        at(0),
        &tokens,
        &hud,
        false,
    );
    with_hud.push(
        OverlayEvent::SavePressed {
            requested_ms: 30_000,
            held_ms: 120_000,
        },
        None,
        at(500),
        &tokens,
        &hud,
        false,
    );
    // Holding the interact keys: the pointer outlines the chip under it,
    // and nothing leaves while they are down, long past the 2.5 s stay.
    let mut held = Board::new();
    held.push(OverlayEvent::Stalled, None, at(0), &tokens, &s, false);
    held.push(
        OverlayEvent::WrongTarget {
            focused: "Discord.exe".into(),
            key: "Alt+F11".into(),
        },
        None,
        at(200),
        &tokens,
        &s,
        false,
    );
    held.hold(at(1000), &Tokens::builtin());
    let (w, h) = stage(&Tokens::builtin(), &s);
    // Over the newest chip, past the clear room round the overlay.
    held.point(
        Some((w - 40.0, h - 40.0)),
        at(1000),
        &Tokens::builtin(),
        &s,
        &mut Fonts::embedded(),
    );
    vec![
        (
            "overlay-hud",
            strip(&with_hud, &hud, &[100, 400, 900, 1400]),
        ),
        // A chip arrives: it slides in and settles, then one glint pass crosses it.
        ("overlay-chip-arrives", {
            let mut one = Board::new();
            one.push(OverlayEvent::Stalled, None, at(0), &tokens, &s, false);
            strip(&one, &s, &[150, 280, 320, 360, 420])
        }),
        // Live, then trouble: the warm light takes over from the live one at a glance.
        ("overlay-hud-turns", {
            let mut turns = Board::new();
            turns.hud(Some(Hud::Live), at(0), false);
            turns.hud(Some(Hud::Trouble), at(1000), false);
            strip_over(&turns, &hud, &[1000, 1040, 1080, 1200], Backdrop::Dark)
        }),
        // Capture stalls: the light turns warm and its ring breaks.
        ("overlay-hud-trouble", {
            let mut trouble = Board::new();
            trouble.hud(Some(Hud::Trouble), at(0), false);
            strip_over(&trouble, &hud, &[1000], Backdrop::Dark)
        }),
        ("overlay-interact", strip(&held, &s, &[1500, 6000])),
        (
            "overlay-chips",
            strip(&chips, &s, &[100, 500, 900, 1300, 1700, 2400]),
        ),
        (
            "overlay-catch",
            strip(&saved, &drawer, &[0, 300, 600, 900, 1300, 1800]),
        ),
        (
            "overlay-catch-bright",
            strip_over(&saved, &drawer, &[300, 600, 900, 1800], Backdrop::Bright),
        ),
        // The streaks meet in the star, which waits for the file and unfolds into it.
        (
            "overlay-convergence",
            strip(&converged, &card, &[30, 90, 150, 250, 350, 450, 700]),
        ),
        (
            "overlay-convergence-bright",
            strip_over(&converged, &card, &[90, 250, 450, 700], Backdrop::Bright),
        ),
        (
            "overlay-convergence-failed",
            strip(&converged_failed, &card, &[250, 450, 900]),
        ),
        // A third save: the two before move back round the orbit, their trails lit
        // only while they move; then the whole contracts into a glint and goes.
        (
            "overlay-orbit",
            strip(&orbit, &s, &[2430, 2490, 2560, 2700, 2850, 3100, 3700]),
        ),
        (
            "overlay-orbit-bright",
            strip_over(&orbit, &s, &[3700], Backdrop::Bright),
        ),
        (
            "overlay-orbit-leaves",
            strip(&orbit, &s, &[5450, 5500, 5550, 5600, 5640]),
        ),
        (
            "overlay-chips-bright",
            strip_over(&chips, &s, &[2400], Backdrop::Bright),
        ),
        (
            "overlay-catch-failed",
            strip(&failed, &drawer, &[0, 600, 900, 1300]),
        ),
        ("overlay-corner-top-left", corner(Corner::TopLeft)),
        ("overlay-corner-top-right", corner(Corner::TopRight)),
        ("overlay-corner-bottom-left", corner(Corner::BottomLeft)),
    ]
    .into_iter()
    .chain(tray_strips())
    .collect()
}

#[test]
fn every_overlay_strip_matches_its_golden() {
    let bless = std::env::var_os("GLINT_BLESS_SCREENS").is_some();
    let mut failures = Vec::new();
    for (name, png) in strips() {
        let path = golden_dir().join(format!("{name}.png"));
        if bless {
            std::fs::write(&path, &png).expect("written");
            continue;
        }
        let Some(golden) = std::fs::read(&path)
            .ok()
            .and_then(|b| Pixmap::decode_png(&b).ok())
        else {
            failures.push(format!("{name}: missing {}", path.display()));
            continue;
        };
        let fresh = Pixmap::decode_png(&png).expect("decodes");
        if (golden.width(), golden.height()) != (fresh.width(), fresh.height()) {
            failures.push(format!("{name}: size changed"));
            continue;
        }
        let over = golden
            .data()
            .chunks(4)
            .zip(fresh.data().chunks(4))
            .filter(|(a, b)| {
                a.iter()
                    .zip(b.iter())
                    .any(|(x, y)| x.abs_diff(*y) > CHANNEL_TOLERANCE)
            })
            .count();
        let share = over as f64 / f64::from(golden.width() * golden.height());
        if share > PIXEL_SHARE {
            failures.push(format!("{name}: {:.2}% of pixels changed", share * 100.0));
        }
    }
    assert!(
        failures.is_empty(),
        "overlay strips differ:\n  {}\nIf intended: GLINT_BLESS_SCREENS=1, look, commit.",
        failures.join("\n  ")
    );
}

/// The time to draw a save's whole life as the overlay's window does, 60 times a
/// second for as long as anything shows, and only where the board says it changed.
/// Only the drawing: handing the picture to Windows comes on top of each.
#[test]
#[ignore = "a measurement on the processor alone: run it in release, with --nocapture"]
fn a_save_s_drawing_cost_over_its_whole_stay() {
    let tokens = Tokens::builtin();
    let mut fonts = Fonts::embedded();
    let frame = std::time::Duration::from_nanos(1_000_000_000 / 60);
    for seconds in [2.5f32, 10.0] {
        for scale in [1.0f32, 1.5] {
            let settings = Overlay {
                seconds,
                ..Overlay::default()
            };
            let board = saves(&settings, &[0], 300, false);
            let (w, h) = stage(&tokens, &settings);
            let (w, h) = ((w as f32 * scale).ceil(), (h as f32 * scale).ceil());
            let mut told = Vec::new();
            for only_changes in [false, true] {
                let mut best = std::time::Duration::MAX;
                let mut drawn = 0;
                for _ in 0..7 {
                    let started = std::time::Instant::now();
                    let (mut now, mut seen) = (at(300), at(300));
                    drawn = 0;
                    while !board.idle(now, &tokens) {
                        if !only_changes || drawn == 0 || board.changed(seen, now, &tokens) {
                            let scene = board
                                .scene(now, &tokens, &settings, scale, &mut fonts)
                                .expect("shown");
                            let mut layer = Pixmap::new(w as u32, h as u32).expect("layer");
                            draw_items_with_text(
                                &mut layer,
                                &scene,
                                &tokens,
                                Theme::Dark,
                                Transform::from_scale(scale, scale),
                                &mut fonts,
                            );
                            drawn += 1;
                        }
                        (seen, now) = (now, now + frame);
                    }
                    best = best.min(started.elapsed());
                }
                told.push(format!("{drawn} pictures in {best:.1?}"));
            }
            println!(
                "a {seconds} s stay at scale {scale}: {}",
                told.join(", then ")
            );
        }
    }
}
