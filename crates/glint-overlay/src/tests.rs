#![expect(
    clippy::wildcard_enum_match_arm,
    reason = "a test picks one item out of a scene"
)]

use std::sync::Arc;
use std::time::Duration;

use glint_core::clock::Timestamp;
use glint_core::config::{Corner, Overlay};
use glint_core::events::{Hud, OverlayEvent};
use glint_core::ipc::Failure;
use glint_core::tokens::Tokens;
use glint_ui::motion::{Glint, GlintKind};
use glint_ui::scene::{Item, Light, Picture, Rect, Scene, Tone};
use glint_ui::text::Fonts;

use crate::board::{Action, Board, Hit, MAX_CHIPS, SAVE_TIMEOUT, stage};

fn at(ms: u64) -> Timestamp {
    Timestamp::from_nanos(ms * 1_000_000)
}

fn settings() -> Overlay {
    Overlay::default()
}

/// With Convergence off: a save opens the drawer card.
fn drawer() -> Overlay {
    Overlay {
        orbit: false,
        convergence: false,
        ..Overlay::default()
    }
}

fn scene(board: &Board, now: Timestamp, settings: &Overlay) -> Option<Scene> {
    let tokens = Tokens::builtin();
    let mut fonts = Fonts::embedded();
    board.scene(now, &tokens, settings, 1.0, &mut fonts)
}

fn ids(scene: &Scene) -> Vec<&'static str> {
    scene
        .items
        .iter()
        .map(|i| match i {
            Item::Glass { id, .. }
            | Item::Ring { id, .. }
            | Item::Rim { id, .. }
            | Item::Arc { id, .. }
            | Item::Fill { id, .. }
            | Item::Line { id, .. }
            | Item::Image { id, .. }
            | Item::Shadow { id, .. }
            | Item::Bloom { id, .. }
            | Item::Thumb { id, .. }
            | Item::Frost { id, .. }
            | Item::Light { id, .. }
            | Item::Intro { id, .. }
            | Item::Text { id, .. } => *id,
        })
        .collect()
}

/// Whether something on `board` moves at `now`.
fn moves(board: &Board, now: Timestamp) -> bool {
    board.next_change(now, &Tokens::builtin()) == Some(now)
}

/// Every plate named `name`: its rect, scale, brightness and opacity.
fn lenses(scene: &Scene, name: &str) -> Vec<(Rect, f64, f64, f64)> {
    scene
        .items
        .iter()
        .filter_map(|i| match i {
            Item::Light {
                id,
                light:
                    Light::Plate {
                        rect,
                        scale,
                        brightness,
                        ..
                    },
                opacity,
            } if *id == name => Some((*rect, *scale, *brightness, *opacity)),
            _ => None,
        })
        .collect()
}

fn lens(scene: &Scene, name: &str) -> Option<Rect> {
    lenses(scene, name).first().map(|l| l.0)
}

fn chips(scene: &Scene) -> Vec<(f64, f64, f64)> {
    lenses(scene, "chip")
        .into_iter()
        .map(|(rect, _, _, opacity)| (rect.x, rect.y, opacity))
        .collect()
}

#[test]
fn an_empty_board_is_idle_and_draws_nothing() {
    let tokens = Tokens::builtin();
    let board = Board::new();
    assert!(board.idle(at(0), &tokens));
    assert!(scene(&board, at(0), &settings()).is_none());
}

#[test]
fn a_chip_enters_holds_leaves_and_then_the_board_is_idle() {
    let tokens = Tokens::builtin();
    let s = settings();
    let mut board = Board::new();
    board.push(OverlayEvent::Stalled, None, at(1000), &tokens, &s, false);
    assert!(!board.idle(at(1000), &tokens));
    let mid = scene(&board, at(2000), &s).expect("shown");
    assert_eq!(chips(&mid).len(), 1);
    assert!(
        (chips(&mid)[0].2 - 1.0).abs() < 1e-9,
        "fully in while it holds"
    );
    // It slides in from the corner's side: at its start it is further out.
    let start = scene(&board, at(1001), &s).expect("shown");
    assert!(chips(&start)[0].0 > chips(&mid)[0].0);
    let hold_end = at(1000 + (s.seconds * 1000.0) as u64);
    let leave = tokens.beats(tokens.motion.catch.exit_beats);
    assert!(!board.idle(hold_end, &tokens));
    assert!(board.idle(hold_end + leave, &tokens));
    board.prune(hold_end + leave, &tokens);
    assert!(scene(&board, hold_end + leave, &s).is_none());
}

#[test]
fn with_reduced_motion_a_chip_fades_in_place_even_without_a_catch() {
    let tokens = Tokens::builtin();
    let s = settings();
    let mut board = Board::new();
    board.push(OverlayEvent::Stalled, None, at(1000), &tokens, &s, true);
    let start = scene(&board, at(1001), &s).expect("shown");
    let mid = scene(&board, at(2000), &s).expect("shown");
    assert_eq!(chips(&start)[0].0, chips(&mid)[0].0, "no slide");
    assert!(chips(&start)[0].2 < chips(&mid)[0].2, "it fades in");
}

#[test]
fn the_same_event_restarts_its_stay_instead_of_stacking_and_the_oldest_leave() {
    let tokens = Tokens::builtin();
    let s = settings();
    let mut board = Board::new();
    board.push(OverlayEvent::Stalled, None, at(0), &tokens, &s, false);
    board.push(OverlayEvent::Stalled, None, at(2000), &tokens, &s, false);
    assert_eq!(chips(&scene(&board, at(2100), &s).expect("shown")).len(), 1);
    // Still there after the first one's stay would have ended.
    assert!(chips(&scene(&board, at(3500), &s).expect("shown"))[0].2 > 0.99);

    let mut board = Board::new();
    for (i, e) in [
        OverlayEvent::Stalled,
        OverlayEvent::SilentTrack,
        OverlayEvent::BufferReset,
        OverlayEvent::MicMuted(true),
        OverlayEvent::WebcamToggled(false),
    ]
    .into_iter()
    .enumerate()
    {
        board.push(e, None, at(i as u64 * 10), &tokens, &s, false);
    }
    let later = scene(&board, at(2000), &s).expect("shown");
    let shown = chips(&later).iter().filter(|c| c.2 > 0.99).count();
    assert_eq!(shown, MAX_CHIPS, "the oldest left early");
}

#[test]
fn newer_chips_push_older_ones_along_and_corners_decide_the_side() {
    let tokens = Tokens::builtin();
    let mut s = settings();
    let mut board = Board::new();
    board.push(OverlayEvent::Stalled, None, at(0), &tokens, &s, false);
    board.push(
        OverlayEvent::SilentTrack,
        None,
        at(1000),
        &tokens,
        &s,
        false,
    );
    let both = chips(&scene(&board, at(1900), &s).expect("shown"));
    let (w, h) = far(&tokens, &s);
    let b = crate::board::room(&tokens, &s);
    // Bottom-right: the newest sits at the bottom, the older one above it.
    assert!(both[1].1 > both[0].1);
    assert!((both[1].1 + tokens.overlay.chip - h).abs() < 1e-6);
    assert!(both[0].0 > w / 2.0, "right-aligned");
    s.corner = Corner::TopLeft;
    let left = chips(&scene(&board, at(1900), &s).expect("shown"));
    assert!((left[1].1 - b).abs() < 1e-6, "the newest at the top");
    assert!((left[0].0 - b).abs() < 1e-6, "left-aligned");
}

/// Where what the overlay shows ends, right and bottom: its stage less the room
/// round it for light.
fn far(tokens: &Tokens, s: &Overlay) -> (f64, f64) {
    let (w, h) = stage(tokens, s);
    let room = crate::board::room(tokens, s);
    (w - room, h - room)
}

fn thumbnail() -> Picture {
    Picture {
        key: 9,
        width: 16,
        height: 9,
        bgra: Arc::from(vec![200u8; 16 * 9 * 4]),
    }
}

#[test]
fn a_save_catches_the_moment_and_settles_with_the_real_thumbnail() {
    let tokens = Tokens::builtin();
    let s = drawer();
    let mut board = Board::new();
    press(&mut board, &s, at(1000));
    // Acknowledged at once: the card and its ring are there 50 ms after the press.
    let ack = scene(&board, at(1050), &s).expect("shown");
    assert!(ids(&ack).contains(&"card") && ids(&ack).contains(&"ring track"));
    // The file is written 300 ms later: the real thumbnail comes into the card.
    board.push(
        OverlayEvent::Saved {
            duration_ms: 30_000,
            requested_ms: 30_000,
            thumbnail: String::new(),
            clip: String::new(),
            game: "Roblox".into(),
        },
        Some(thumbnail()),
        at(1300),
        &tokens,
        &s,
        false,
    );
    let settled = scene(&board, at(2500), &s).expect("shown");
    assert!(
        settled
            .items
            .iter()
            .any(|i| matches!(i, Item::Image { id: "thumb", .. }))
    );
    // It leaves and the board goes idle.
    assert!(board.idle(at(30_000), &tokens));
}

#[test]
fn a_failed_save_dims_and_names_a_full_disk_and_a_lost_answer_times_out() {
    let tokens = Tokens::builtin();
    let s = drawer();
    let mut board = Board::new();
    press(&mut board, &s, at(0));
    board.push(
        OverlayEvent::SaveFailed(Failure::DiskFull),
        None,
        at(200),
        &tokens,
        &s,
        false,
    );
    let failed = scene(&board, at(1500), &s).expect("shown");
    assert!(ids(&failed).contains(&"failure word"));
    assert!(
        !failed
            .items
            .iter()
            .any(|i| matches!(i, Item::Image { id: "thumb", .. } | Item::Thumb { .. }))
    );

    let mut lost = Board::new();
    press(&mut lost, &s, at(0));
    assert!(!lost.idle(at(5_000), &tokens), "waits for the saver");
    assert!(lost.idle(at(0) + SAVE_TIMEOUT, &tokens));
}

#[test]
fn opacity_scales_everything_and_a_short_save_is_shown_short() {
    let tokens = Tokens::builtin();
    let mut s = settings();
    s.opacity = 0.5;
    let mut board = Board::new();
    board.push(OverlayEvent::Stalled, None, at(0), &tokens, &s, false);
    let half = chips(&scene(&board, at(1000), &s).expect("shown"));
    assert!((half[0].2 - 0.5).abs() < 1e-9);

    let s = drawer();
    let card = |duration_ms: u64| {
        let mut board = Board::new();
        board.push(
            OverlayEvent::Saved {
                duration_ms,
                requested_ms: 30_000,
                thumbnail: String::new(),
                clip: String::new(),
                game: "Roblox".into(),
            },
            None,
            at(0),
            &tokens,
            &s,
            false,
        );
        // As the glint has gone round: a short save lit its share of the ring.
        let caught = Tokens::builtin().beats(Tokens::builtin().motion.catch.catch_beats);
        let scene = scene(&board, at(caught.as_millis() as u64), &s).expect("shown");
        scene
            .items
            .iter()
            .find_map(|i| match i {
                Item::Light {
                    id: "ring lit",
                    light: Light::Mark { sweep_turn, .. },
                    ..
                } => Some(*sweep_turn),
                _ => None,
            })
            .expect("a ring")
    };
    let (short, full) = (card(12_000), card(30_000));
    assert!(
        full > 0.99 && (short - 0.4).abs() < 0.01,
        "a short save lights less of the ring: {short} of {full}"
    );
}

fn hud_settings() -> Overlay {
    Overlay {
        hud: true,
        ..Overlay::default()
    }
}

#[test]
fn the_hud_sits_in_the_corner_still_and_is_drawn_only_when_it_changes() {
    let tokens = Tokens::builtin();
    let s = hud_settings();
    let mut board = Board::new();
    board.hud(Some(Hud::Live), at(0), false);
    assert!(moves(&board, at(100)), "it fades in");
    assert!(
        board.next_change(at(2000), &tokens).is_none(),
        "then it is still"
    );
    assert!(
        !board.idle(at(60_000), &tokens),
        "and stays while capturing"
    );
    let shown = scene(&board, at(2000), &s).expect("shown");
    let (w, h) = far(&tokens, &s);
    let hud = lens(&shown, "hud").expect("the HUD");
    assert!((hud.y + hud.h - h).abs() < 1e-6, "at the bottom edge");
    assert!((hud.x + hud.w - w).abs() < 1e-6, "at the right edge");
    let tone = |scene: &Scene| {
        scene.items.iter().find_map(|i| match i {
            Item::Light {
                id: "hud light",
                light: Light::Mark { tone, .. },
                ..
            } => Some(*tone),
            _ => None,
        })
    };
    assert_eq!(tone(&shown), Some(Tone::Accent), "a quiet live light");
    // The same state: nothing to draw. Trouble: one change, and the light is warm.
    let before = board.revision();
    board.hud(Some(Hud::Live), at(3000), false);
    assert_eq!(board.revision(), before);
    board.hud(Some(Hud::Trouble), at(4000), false);
    assert_eq!(board.revision(), before + 1);
    let warm = scene(&board, at(4000), &s).expect("shown");
    assert_eq!(tone(&warm), Some(Tone::Warm));
    // The live light hands over to the warm one at a glance, then it is still.
    let tones = |t: u64| -> Vec<(Tone, f64)> {
        scene(&board, at(t), &s)
            .expect("shown")
            .items
            .iter()
            .filter_map(|i| match i {
                Item::Light {
                    id: "hud light",
                    light: Light::Mark { tone, .. },
                    opacity,
                } => Some((*tone, *opacity / tokens.overlay.mark)),
                _ => None,
            })
            .collect()
    };
    let over = tokens.beats(tokens.tiers.constant.max_beats).as_millis() as u64;
    let mid = tones(4000 + over / 2);
    assert_eq!(mid.len(), 2, "both lights, mid-way");
    assert!(mid.iter().all(|(_, o)| *o > 0.0 && *o < 1.0));
    assert!(moves(&board, at(4000 + over / 2)));
    assert_eq!(tones(4000 + over), vec![(Tone::Warm, 1.0)]);
    assert!(
        board.next_change(at(4000 + over), &tokens).is_none(),
        "still again"
    );
    // Capture stops: it leaves, and the board goes idle.
    board.hud(None, at(5000), false);
    assert!(moves(&board, at(5100)));
    assert!(board.idle(at(7000), &tokens));
}

#[test]
fn the_hud_ring_draws_itself_on_as_the_light_arrives() {
    let tokens = Tokens::builtin();
    let s = hud_settings();
    let enter = tokens.beats(tokens.tiers.common.max_beats * 2.0 / 3.0);
    let ring = |board: &Board, t: Duration| -> f64 {
        scene(board, at(t.as_millis() as u64), &s)
            .expect("shown")
            .items
            .iter()
            .filter_map(|i| match i {
                Item::Light {
                    id: "hud ring",
                    light: Light::Mark { sweep_turn, .. },
                    ..
                } => Some(*sweep_turn),
                _ => None,
            })
            .sum()
    };
    let mut board = Board::new();
    board.hud(Some(Hud::Live), at(0), false);
    let half = ring(&board, enter / 2);
    assert!(half > 0.0 && half < 1.0, "half drawn: {half}");
    assert!(
        (ring(&board, enter) - 1.0).abs() < 1e-9,
        "closed once it is in"
    );
    // Reduced motion: the whole ring, fading in.
    let mut reduced = Board::new();
    reduced.hud(Some(Hud::Live), at(0), true);
    assert!((ring(&reduced, enter / 2) - 1.0).abs() < 1e-9);
}

#[test]
fn the_hud_alone_takes_no_clicks_a_chip_does() {
    let tokens = Tokens::builtin();
    let s = hud_settings();
    let mut board = Board::new();
    board.hud(Some(Hud::Live), at(0), false);
    assert!(!board.interactive(at(1000), &tokens));
    board.push(OverlayEvent::Stalled, None, at(1000), &tokens, &s, false);
    assert!(board.interactive(at(1500), &tokens));
    let leave = tokens.beats(tokens.motion.catch.exit_beats);
    let gone = at(1000) + Duration::from_secs_f32(s.seconds) + leave;
    assert!(!board.interactive(gone, &tokens));
}

#[test]
fn with_the_hud_on_the_catch_and_chips_start_past_it() {
    let tokens = Tokens::builtin();
    let s = hud_settings();
    let mut board = Board::new();
    board.hud(Some(Hud::Live), at(0), false);
    board.push(OverlayEvent::Stalled, None, at(0), &tokens, &s, false);
    let shown = scene(&board, at(1000), &s).expect("shown");
    let (_, h) = far(&tokens, &s);
    let chip = chips(&shown)[0];
    let room = tokens.overlay.hud + tokens.space.sm;
    assert!((chip.1 + tokens.overlay.chip - (h - room)).abs() < 1e-6);
    // Off, the stage has no row for it and no HUD is drawn.
    let off = settings();
    assert!(far(&tokens, &off).1 + room - h < 1e-6);
    let plain = scene(&board, at(1000), &off).expect("shown");
    assert!(!ids(&plain).contains(&"hud"));
}

#[test]
fn holding_the_keys_keeps_everything_and_release_gives_the_time_back() {
    let tokens = Tokens::builtin();
    let s = settings(); // 2.5 s stays
    let mut board = Board::new();
    board.push(OverlayEvent::Stalled, None, at(0), &tokens, &s, false);
    board.hold(at(1000), &tokens);
    assert!(board.held());
    // Long past its stay, still fully there while held.
    let held = chips(&scene(&board, at(10_000), &s).expect("shown"));
    assert!((held[0].2 - 1.0).abs() < 1e-9);
    assert!(!board.idle(at(60_000), &tokens));
    // Released at 11 s with 1.5 s of its stay left: it leaves at 12.5 s.
    board.release(at(11_000), &tokens);
    let after = chips(&scene(&board, at(12_400), &s).expect("shown"));
    assert!((after[0].2 - 1.0).abs() < 1e-9);
    let leave = tokens.beats(tokens.motion.catch.exit_beats);
    assert!(board.idle(at(12_500) + leave, &tokens));
}

#[test]
fn a_held_catch_waits_and_its_card_reveals_the_clip() {
    let tokens = Tokens::builtin();
    let s = drawer();
    let mut fonts = Fonts::embedded();
    let mut board = Board::new();
    board.push(
        OverlayEvent::Saved {
            duration_ms: 30_000,
            requested_ms: 30_000,
            thumbnail: String::new(),
            clip: "clips/a.mp4".into(),
            game: "Roblox".into(),
        },
        None,
        at(0),
        &tokens,
        &s,
        false,
    );
    board.hold(at(1000), &tokens);
    assert!(
        !board.idle(at(30_000), &tokens),
        "the card stays while held"
    );
    let card = lens(&scene(&board, at(30_000), &s).expect("shown"), "card").expect("a card");
    let hit = board.hit(card.center(), at(30_000), &tokens, &s, &mut fonts);
    assert_eq!(hit, Some(Hit::Card));
    assert_eq!(
        board.act(Hit::Card, at(30_000)),
        Some(Action::Reveal("clips/a.mp4".into()))
    );
    board.release(at(31_000), &tokens);
    assert!(board.idle(at(60_000), &tokens));
}

#[test]
fn the_chip_under_the_pointer_lifts_and_a_click_dips_it() {
    let tokens = Tokens::builtin();
    let mut fonts = Fonts::embedded();
    let s = settings();
    let mut board = Board::new();
    board.push(OverlayEvent::Stalled, None, at(0), &tokens, &s, false);
    board.hold(at(500), &tokens);
    let chip = |board: &Board, t| lenses(&scene(board, at(t), &s).expect("shown"), "chip")[0];
    let rest = chip(&board, 1000);
    let awake = tokens.overlay.awake;
    assert!((rest.2 - awake).abs() < 1e-9, "awake, not lifted");
    let over = rest.0.center();
    board.point(Some(over), at(1000), &tokens, &s, &mut fonts);
    let lift = tokens.beats(tokens.overlay.lift_beats);
    let lifted = chip(&board, 1000 + lift.as_millis() as u64);
    assert!(
        (lifted.2 - tokens.overlay.lift).abs() < 1e-9,
        "its light rises"
    );
    // Away: it settles back, still awake.
    board.point(Some((0.0, 0.0)), at(2000), &tokens, &s, &mut fonts);
    let back = chip(&board, 2000 + lift.as_millis() as u64);
    assert!((back.2 - awake).abs() < 1e-9);
    // A click dips it, and it springs back while it leaves.
    board.point(Some(over), at(3000), &tokens, &s, &mut fonts);
    board.act(Hit::Chip("stalled"), at(3000));
    assert!(chip(&board, 3000).1 < 1.0, "it dips");
    assert!(chip(&board, 3000).1 >= tokens.overlay.press - 1e-9);
}

#[test]
fn a_chip_that_needs_a_look_is_warm_light_and_news_is_cool() {
    let tokens = Tokens::builtin();
    let s = settings();
    let tone_of = |event: OverlayEvent| {
        let mut board = Board::new();
        board.push(event, None, at(0), &tokens, &s, false);
        scene(&board, at(1000), &s)
            .expect("shown")
            .items
            .iter()
            .find_map(|i| match i {
                Item::Light {
                    id: "chip",
                    light: Light::Plate { tone, .. },
                    ..
                } => Some(*tone),
                _ => None,
            })
            .expect("a chip")
    };
    assert_eq!(tone_of(OverlayEvent::Stalled), Tone::Warm);
    assert_eq!(tone_of(OverlayEvent::LowDisk { free_gb: 4 }), Tone::Warm);
    let offer = OverlayEvent::DisplayOffer {
        game: "Roblox".into(),
        key: "Alt+F11".into(),
    };
    assert_eq!(
        tone_of(offer),
        Tone::Warm,
        "the window could not be captured"
    );
    assert_eq!(
        tone_of(OverlayEvent::BufferReady { seconds: 30 }),
        Tone::Accent
    );
    let armed = OverlayEvent::Armed {
        game: "Roblox".into(),
    };
    assert_eq!(tone_of(armed), Tone::Accent);
}

#[test]
fn the_overlays_own_motions_keep_to_their_tiers() {
    // hover, press and a glance are constant; entering is common.
    let tokens = Tokens::builtin();
    let constant = tokens.tiers.constant.max_beats;
    assert!(tokens.overlay.lift_beats <= constant, "lift and wake");
    assert!(
        tokens.motion.glint_pass.shortest_beats <= constant,
        "the hover sweep"
    );
    assert!(
        tokens.overlay.press < 1.0 && tokens.overlay.press > 0.9,
        "a dip, not a jump"
    );
    let common = &tokens.tiers.common;
    let enter = common.max_beats * 2.0 / 3.0;
    assert!(
        enter >= common.min_beats && enter <= common.max_beats,
        "chips and the HUD enter"
    );
}

#[test]
fn holding_the_keys_wakes_what_takes_a_click_and_letting_go_settles_it() {
    let tokens = Tokens::builtin();
    let s = settings();
    let mut board = Board::new();
    board.push(OverlayEvent::Stalled, None, at(0), &tokens, &s, false);
    let light =
        |board: &Board, t: u64| lenses(&scene(board, at(t), &s).expect("shown"), "chip")[0].2;
    assert!((light(&board, 1000) - 1.0).abs() < 1e-9, "at rest");
    let wake = tokens.beats(tokens.overlay.lift_beats).as_millis() as u64;
    board.hold(at(1000), &tokens);
    let halfway = light(&board, 1000 + wake / 2);
    assert!(halfway > 1.0 && halfway < tokens.overlay.awake, "it wakes");
    assert!((light(&board, 1000 + wake) - tokens.overlay.awake).abs() < 1e-9);
    // Let go early: it settles from where it is, never jumping.
    board.release(at(1000 + wake * 2), &tokens);
    let just = light(&board, 1000 + wake * 2);
    assert!((just - tokens.overlay.awake).abs() < 1e-9, "no jump");
    assert!(
        (light(&board, 1000 + wake * 3) - 1.0).abs() < 1e-9,
        "settled"
    );
}

#[test]
fn a_chip_arrives_quietly_with_no_glint() {
    // the quiet material; only a written clip's card carries a glint.
    let tokens = Tokens::builtin();
    let s = settings();
    let enter = tokens.beats(tokens.tiers.common.max_beats * 2.0 / 3.0);
    let pass = Glint::duration(&tokens, GlintKind::Full, false);
    let mut board = Board::new();
    board.push(OverlayEvent::Stalled, None, at(0), &tokens, &s, false);
    for t in [enter / 2, enter + pass / 2, enter + pass * 2] {
        let scene = scene(&board, at(t.as_millis() as u64), &s).expect("shown");
        assert!(scene.items.iter().all(|i| !matches!(
            i,
            Item::Light {
                id: "chip",
                light: Light::Plate { glint: Some(_), .. },
                ..
            }
        )));
    }
}

#[test]
fn clicking_wrong_target_retargets_and_any_chip_clicked_leaves() {
    let tokens = Tokens::builtin();
    let s = settings();
    let mut fonts = Fonts::embedded();
    let mut board = Board::new();
    board.push(OverlayEvent::Stalled, None, at(0), &tokens, &s, false);
    board.push(
        OverlayEvent::WrongTarget {
            focused: "Discord.exe".into(),
            key: "Alt+F11".into(),
        },
        None,
        at(0),
        &tokens,
        &s,
        false,
    );
    board.hold(at(500), &tokens);
    let shown = chips(&scene(&board, at(1000), &s).expect("shown"));
    // The newest (wrong target) sits at the corner, the older one above it.
    let row = tokens.layout.row;
    let (w, _) = far(&tokens, &s);
    let wrong = (w - 1.0, shown[1].1 + row / 2.0);
    let stalled = (w - 1.0, shown[0].1 + row / 2.0);
    assert_eq!(
        board.hit(wrong, at(1000), &tokens, &s, &mut fonts),
        Some(Hit::Chip("wrong_target"))
    );
    assert_eq!(
        board.act(Hit::Chip("wrong_target"), at(1000)),
        Some(Action::Retarget)
    );
    assert_eq!(
        board.hit(stalled, at(1000), &tokens, &s, &mut fonts),
        Some(Hit::Chip("stalled"))
    );
    assert_eq!(board.act(Hit::Chip("stalled"), at(1000)), None);
    // Both leave now, held or not, and take no more clicks on their way out.
    let leave = tokens.beats(tokens.motion.catch.exit_beats);
    assert_eq!(board.hit(stalled, at(1050), &tokens, &s, &mut fonts), None);
    assert!(board.idle(at(1000) + leave, &tokens));
}

// ---- The preview's sample ---------------------------------------------------------

#[test]
fn the_preview_sample_is_the_overlay_settled_with_what_it_shows() {
    use crate::preview::{Sample, sample};
    let tokens = Tokens::builtin();
    let with = |settings: &Overlay| {
        let (board, at, shown) = sample(
            settings,
            Sample {
                game: "Roblox".into(),
                seconds: 30,
                thumbnail: Some(thumbnail()),
            },
            &tokens,
        );
        // Settled: nothing moves in or out at the moment it is drawn, and the stay
        // outlasts it.
        assert!(!board.idle(at, &tokens));
        let later = at + Duration::from_millis(500);
        assert_eq!(
            chips(&scene(&board, at, &shown).expect("shown")),
            chips(&scene(&board, later, &shown).expect("shown"))
        );
        scene(&board, at, &shown).expect("shown")
    };
    // Everything on: the HUD, the written clip's card with its thumbnail, and two
    // chips (Armed and Ready).
    let mut all = settings();
    all.hud = true;
    let shown = with(&all);
    let found = ids(&shown);
    assert!(found.contains(&"thumb"), "{found:?}");
    assert!(found.contains(&"caption game"), "{found:?}");
    assert_eq!(chips(&shown).len(), 2);
    // Off, it still shows (the page dims it); saves hidden take the catch away;
    // Armed and Ready hidden bring the next two.
    let mut off = settings();
    off.enabled = false;
    off.hidden = vec!["saved".into(), "armed".into(), "ready".into()];
    let shown = with(&off);
    let found = ids(&shown);
    assert!(
        !found.contains(&"thumb") && !found.contains(&"ring track"),
        "{found:?}"
    );
    assert_eq!(chips(&shown).len(), 2);
}

#[test]
fn the_live_preview_plays_the_sample_at_its_pace_with_only_what_shows() {
    use crate::preview::{Pace, steps};
    let pace = Pace::of(&Tokens::builtin());
    let names = |settings: &Overlay| -> Vec<(Duration, &'static str)> {
        steps(settings, "Roblox", 30, "frame.png", pace)
            .iter()
            .map(|s| (s.after, s.event.name()))
            .collect()
    };
    // The press at once, the clip written as the catch's demo writes it, then the
    // two chips a gap apart, the first last so it sits nearest the corner.
    let (w, g) = (pace.written, pace.gap);
    assert_eq!(
        names(&settings()),
        vec![
            (Duration::ZERO, "pressed"),
            (w, "saved"),
            (w + g, "ready"),
            (w + 2 * g, "armed"),
        ]
    );
    // The written card is the game's frame, and reveals no clip.
    let all = steps(&settings(), "Roblox", 30, "frame.png", pace);
    assert!(all.iter().any(|s| matches!(
        &s.event,
        OverlayEvent::Saved { thumbnail, clip, game, duration_ms: 30_000, .. }
            if thumbnail == "frame.png" && clip.is_empty() && game == "Roblox"
    )));
    // An event switched off is left out; the next shown takes its place, and what
    // remains starts at once.
    let mut some = settings();
    some.hidden = vec!["saved".into(), "ready".into()];
    assert_eq!(
        names(&some),
        vec![(Duration::ZERO, "low_disk"), (g, "armed")]
    );
    // The press hidden, the card still lands when the clip is written.
    some.hidden = vec!["pressed".into()];
    assert_eq!(names(&some).first(), Some(&(w, "saved")));
    // Everything hidden: nothing to play.
    some.hidden = glint_core::events::NAMES
        .iter()
        .map(|n| (*n).to_owned())
        .collect();
    assert!(names(&some).is_empty());
}

// ---- Convergence and the orbit ---------------------------------------------------

/// A save of 30 s pressed on `board` at `now`, the buffer holding 120 s.
fn press(board: &mut Board, s: &Overlay, now: Timestamp) {
    let pressed = OverlayEvent::SavePressed {
        requested_ms: 30_000,
        held_ms: 120_000,
    };
    board.push(pressed, None, now, &Tokens::builtin(), s, false);
}

/// A save pressed at `press` ms and written `after` ms later, onto `board`.
fn save(board: &mut Board, s: &Overlay, pressed: u64, after: u64, clip: &str) {
    let tokens = Tokens::builtin();
    press(board, s, at(pressed));
    board.push(
        OverlayEvent::Saved {
            duration_ms: 30_000,
            requested_ms: 30_000,
            thumbnail: String::new(),
            clip: clip.into(),
            game: "Roblox".into(),
        },
        Some(thumbnail()),
        at(pressed + after),
        &tokens,
        s,
        false,
    );
}

/// The save waiting on `board` is written at `now` ms: 30 s, with its picture.
fn save_answered(board: &mut Board, s: &Overlay, now: u64) {
    let saved = OverlayEvent::Saved {
        duration_ms: 30_000,
        requested_ms: 30_000,
        thumbnail: String::new(),
        clip: String::new(),
        game: "Roblox".into(),
    };
    board.push(
        saved,
        Some(thumbnail()),
        at(now),
        &Tokens::builtin(),
        s,
        false,
    );
}

/// The newest clip's picture: its rect and strength.
fn newest(scene: &Scene) -> Option<(Rect, f64)> {
    scene.items.iter().find_map(|i| match i {
        Item::Image {
            id: "thumb",
            rect,
            opacity,
            ..
        } => Some((*rect, *opacity)),
        _ => None,
    })
}

#[test]
fn convergence_hugs_its_corner_by_the_inset_at_any_size() {
    let tokens = Tokens::builtin();
    for orbit in [true, false] {
        for size in [1.0f32, 1.5] {
            let s = Overlay {
                orbit,
                size,
                ..settings()
            };
            let mut board = Board::new();
            save(&mut board, &s, 0, 300, "");
            let card = lens(&scene(&board, at(2000), &s).expect("shown"), "card light")
                .expect("the newest card");
            let (w, h) = stage(&tokens, &s);
            // Stage px times the size setting are logical px on the display.
            let k = f64::from(size);
            assert!(((w - card.x - card.w) * k - tokens.overlay.inset).abs() < 1e-6);
            assert!(((h - card.y - card.h) * k - tokens.overlay.inset).abs() < 1e-6);
        }
    }
}

#[test]
fn the_press_shows_at_once_and_the_clip_only_once_written() {
    let tokens = Tokens::builtin();
    let s = settings();
    let mut board = Board::new();
    press(&mut board, &s, at(0));
    let pressed = scene(&board, at(16), &s).expect("shown");
    assert!(ids(&pressed).contains(&"streak"), "seen in the first frame");
    let waiting = scene(&board, at(2000), &s).expect("still shown");
    assert!(ids(&waiting).contains(&"star") && newest(&waiting).is_none());
    // The saver never answers: it gives up and goes.
    let leave = tokens.beats(tokens.motion.convergence.dissipate_beats);
    assert!(!board.idle(at(5_000), &tokens));
    assert!(board.idle(at(0) + SAVE_TIMEOUT + leave, &tokens));
}

#[test]
fn a_save_during_the_way_out_grows_back_from_where_it_stood() {
    let tokens = Tokens::builtin();
    for orbit in [true, false] {
        let s = Overlay {
            orbit,
            ..settings()
        };
        let mut board = Board::new();
        save(&mut board, &s, 0, 300, "");
        // The stay ends 2.5 s after the unfold; halfway out, a new press.
        let unfold = tokens.beats(tokens.motion.convergence.materialize_beats);
        let out = at(300) + unfold + Duration::from_millis(2500 + 90);
        let rest = newest(&scene(&board, at(2000), &s).expect("staying")).expect("a card");
        let before = newest(&scene(&board, out, &s).expect("leaving")).expect("a card");
        assert!(before.0.w < rest.0.w, "contracting");
        board.push(
            OverlayEvent::SavePressed {
                requested_ms: 30_000,
                held_ms: 120_000,
            },
            None,
            out,
            &tokens,
            &s,
            false,
        );
        let at_press = newest(&scene(&board, out, &s).expect("shown")).expect("a card");
        assert!((at_press.0.w - before.0.w).abs() < 1e-6, "no jump: {orbit}");
        let soon = newest(&scene(&board, out + Duration::from_millis(16), &s).expect("shown"))
            .expect("a card");
        assert!(
            soon.0.w >= at_press.0.w - 1e-6,
            "it grows back, not restarts"
        );
    }
}

#[test]
fn round_the_orbit_the_chips_make_way_and_the_newest_takes_the_click() {
    let tokens = Tokens::builtin();
    let s = Overlay {
        seconds: 10.0,
        ..settings()
    };
    let mut fonts = Fonts::embedded();
    let mut board = Board::new();
    board.push(OverlayEvent::Stalled, None, at(0), &tokens, &s, false);
    let alone = chips(&scene(&board, at(1000), &s).expect("shown"))[0].1;
    save(&mut board, &s, 1000, 300, "clips/a.mp4");
    save(&mut board, &s, 2000, 300, "clips/b.mp4");
    let shown = scene(&board, at(2900), &s).expect("shown");
    assert!(
        chips(&shown)[0].1 < alone,
        "the chip moved up out of the way"
    );
    let older = shown.items.iter().filter(|i| i.id() == "older").count();
    assert_eq!(older, 1, "the first save, one place back");
    let card = lens(&shown, "card light").expect("the newest");
    board.hold(at(2900), &tokens);
    let hit = board.hit(card.center(), at(2900), &tokens, &s, &mut fonts);
    assert_eq!(hit, Some(Hit::Card));
    assert_eq!(
        board.act(Hit::Card, at(2900)),
        Some(Action::Reveal("clips/b.mp4".into()))
    );
}

/// A clip that goes on long after its press outlasts the wait for it: it comes as a
/// new one does, growing, not at once at its full size.
#[test]
fn a_clip_written_long_after_its_press_arrives_again() {
    for s in [settings(), drawer()] {
        let mut board = Board::new();
        press(&mut board, &s, at(0));
        assert!(scene(&board, at(14_000), &s).is_some(), "it waits");
        assert!(scene(&board, at(30_000), &s).is_none(), "and gives up");
        save_answered(&mut board, &s, 60_000);
        let area = |ms| {
            let shown = scene(&board, at(ms), &s)?;
            let card = lens(&shown, "card").or_else(|| newest(&shown).map(|n| n.0))?;
            Some(card.w * card.h)
        };
        let settled = area(62_000).expect("the clip");
        let first = area(60_016).unwrap_or(0.0);
        assert!(first < settled * 0.8, "{first} of {settled}");
    }
}

#[test]
fn with_convergence_off_a_second_save_carries_the_drawer_on() {
    let s = drawer();
    let mut board = Board::new();
    save(&mut board, &s, 0, 300, "");
    let open = lens(&scene(&board, at(1500), &s).expect("shown"), "card").expect("card");
    press(&mut board, &s, at(1500));
    let again = lens(&scene(&board, at(1516), &s).expect("shown"), "card").expect("card");
    assert!(
        (again.h - open.h).abs() < 1.0,
        "it stays open, no snap shut"
    );
}

#[test]
fn a_save_whose_answer_is_hidden_is_over_with_its_answer() {
    let tokens = Tokens::builtin();
    let saved = || OverlayEvent::Saved {
        duration_ms: 30_000,
        requested_ms: 30_000,
        thumbnail: String::new(),
        clip: "clips/a.mp4".into(),
        game: "Roblox".into(),
    };
    let failed = || OverlayEvent::SaveFailed(Failure::DiskFull);
    let card = Overlay {
        orbit: false,
        ..settings()
    };
    for shown in [settings(), card, drawer()] {
        for (name, answer) in [("saved", saved()), ("failed", failed())] {
            for reduced in [false, true] {
                let mut s = shown.clone();
                s.hidden = vec![name.into()];
                let mut board = Board::new();
                let pressed = OverlayEvent::SavePressed {
                    requested_ms: 30_000,
                    held_ms: 120_000,
                };
                board.push(pressed, None, at(0), &tokens, &s, reduced);
                let before = scene(&board, at(900), &s);
                board.push(answer.clone(), None, at(900), &tokens, &s, reduced);
                assert_eq!(before, scene(&board, at(900), &s), "it leaves from there");
                assert!(!board.idle(at(950), &tokens), "it goes, it does not vanish");
                assert!(board.idle(at(2000), &tokens), "over: {name} {s:?}");
            }
        }
    }
}

#[test]
fn a_save_answered_out_of_sight_leaves_the_next_one_alone() {
    let tokens = Tokens::builtin();
    for shown in [settings(), drawer()] {
        let mut hidden = shown.clone();
        hidden.hidden = vec!["saved".into()];
        let saved = OverlayEvent::Saved {
            duration_ms: 30_000,
            requested_ms: 30_000,
            thumbnail: String::new(),
            clip: "clips/a.mp4".into(),
            game: "Roblox".into(),
        };
        let mut board = Board::new();
        // Written before its star has formed or its glint gone round: it is seen whole
        // first, as an answer that shows is.
        press(&mut board, &hidden, at(0));
        board.push(saved.clone(), None, at(20), &tokens, &hidden, false);
        assert!(!board.idle(at(150), &tokens));
        // Pressed again on its way out, now with its answer to show: it plays.
        save(&mut board, &shown, 400, 900, "clips/b.mp4");
        assert!(newest(&scene(&board, at(2500), &shown).expect("shown")).is_some());
        // An answer to nothing that shows brings nothing.
        let mut empty = Board::new();
        empty.push(saved, None, at(0), &tokens, &hidden, false);
        assert!(empty.idle(at(0), &tokens));
    }
}

/// A chip's parts: its pill, glyph, name and key, each from where to where across.
fn chip_parts(scene: &Scene) -> Vec<(&'static str, f64, f64)> {
    scene
        .items
        .iter()
        .filter_map(|i| match i {
            Item::Light {
                id: id @ "chip",
                light: Light::Plate { rect, .. },
                ..
            }
            | Item::Image {
                id: id @ "chip glyph",
                rect,
                ..
            }
            | Item::Fill {
                id: id @ "chip key",
                rect,
                ..
            } => Some((*id, rect.x, rect.x + rect.w)),
            Item::Text {
                id: id @ ("chip text" | "chip key text"),
                x,
                run,
                ..
            } => Some((*id, *x, *x + f64::from(run.width))),
            _ => None,
        })
        .collect()
}

#[test]
fn a_chip_is_whole_in_every_corner_at_every_size_however_long_its_name() {
    let tokens = Tokens::builtin();
    let long = "The Elder Scrolls V: Skyrim Special Edition, the Anniversary Upgrade";
    let exe = "FortniteClient-Win64-Shipping.exe";
    let keys = ["Alt+F11", "Ctrl+Alt+Shift+Win+PrintScreen"];
    let mut events = vec![
        (OverlayEvent::Armed { game: long.into() }, 3),
        (OverlayEvent::Retargeted { game: long.into() }, 3),
        (
            OverlayEvent::Armed {
                game: "\u{ac8c}\u{c784}".repeat(40),
            },
            3,
        ),
    ];
    for key in keys {
        events.push((
            OverlayEvent::WrongTarget {
                focused: exe.into(),
                key: key.into(),
            },
            4,
        ));
        events.push((
            OverlayEvent::DisplayOffer {
                game: exe.into(),
                key: key.into(),
            },
            4,
        ));
    }
    let mut fonts = Fonts::embedded();
    for corner in [
        Corner::TopLeft,
        Corner::TopRight,
        Corner::BottomLeft,
        Corner::BottomRight,
    ] {
        for size in [0.5f32, 1.0, 1.25, 2.0] {
            for (event, least) in &events {
                let s = Overlay {
                    corner,
                    size,
                    ..settings()
                };
                let mut board = Board::new();
                board.push(event.clone(), None, at(0), &tokens, &s, false);
                let scale = size * 1.5;
                let shown = board
                    .scene(at(1000), &tokens, &s, scale, &mut fonts)
                    .expect("shown");
                let parts = chip_parts(&shown);
                let room = crate::board::room(&tokens, &s);
                let (w, _) = stage(&tokens, &s);
                assert!(parts.len() >= *least, "{event:?} at {size}: {parts:?}");
                let pill = parts[0];
                assert!(
                    pill.1 >= room - 1e-6 && pill.2 <= w - room + 1e-6,
                    "out of its window ({w}): {event:?} at {size}, {corner:?}: {parts:?}"
                );
                for part in &parts[1..] {
                    assert!(
                        part.1 > pill.1 && part.2 < pill.2,
                        "out of its pill: {event:?} at {size}, {corner:?}: {parts:?}"
                    );
                }
            }
        }
    }
}

#[test]
fn a_chip_s_name_gives_way_at_its_end_and_a_short_one_does_not() {
    let tokens = Tokens::builtin();
    let s = settings();
    let name = |game: &str| {
        let mut board = Board::new();
        board.push(
            OverlayEvent::Armed { game: game.into() },
            None,
            at(0),
            &tokens,
            &s,
            false,
        );
        scene(&board, at(1000), &s)
            .expect("shown")
            .items
            .iter()
            .find_map(|i| match i {
                Item::Text {
                    id: "chip text",
                    run,
                    ..
                } => Some(run.text.clone()),
                _ => None,
            })
            .expect("a name")
    };
    assert_eq!(name("Counter-Strike 2"), "Counter-Strike 2");
    let long = "The Elder Scrolls V: Skyrim Special Edition";
    let cut = name(long);
    let kept = cut.strip_suffix('\u{2026}').expect("an ellipsis");
    assert!(long.starts_with(kept) && kept.len() > 15, "{cut}");
}

// ---- Drawn only when it changes --------------------------------------------------

/// What a window that sleeps until the board next changes shows of it.
#[derive(Default)]
struct Sleeper {
    seen: Timestamp,
    revision: Option<u64>,
    shown: Option<Scene>,
    /// Pictures drawn.
    drawn: usize,
    /// Of those, the same as the one before.
    alike: usize,
}

impl Sleeper {
    /// The time is `now`: it looks if the board said the picture would have changed by
    /// then or something happened, draws what changed, and must then show the board as
    /// it is.
    fn at(&mut self, board: &Board, now: Timestamp, s: &Overlay) {
        let tokens = Tokens::builtin();
        let fresh = scene(board, now, s);
        let heard = self.revision != Some(board.revision());
        let woken = board
            .next_change(self.seen, &tokens)
            .is_some_and(|at| at <= now);
        if heard || woken {
            if heard || board.changed(self.seen, now, &tokens) {
                self.drawn += 1;
                self.alike += usize::from(self.shown == fresh);
                self.shown = fresh.clone();
            }
            self.seen = now;
            self.revision = Some(board.revision());
        }
        assert!(self.shown == fresh, "an old picture stands at {now:?}");
    }

    /// Looks at `board` 60 times a second from `from` to `to`, ms.
    fn play(&mut self, board: &Board, s: &Overlay, from: u64, to: u64) {
        for frame in 0..=(to - from) * 60 / 1000 {
            let now = at(from) + Duration::from_nanos(frame * 1_000_000_000 / 60);
            self.at(board, now, s);
        }
    }
}

#[test]
fn a_chip_is_drawn_while_it_moves_and_not_while_it_stays() {
    let tokens = Tokens::builtin();
    let s = settings();
    let mut board = Board::new();
    board.push(OverlayEvent::Stalled, None, at(0), &tokens, &s, false);
    let mut window = Sleeper::default();
    window.play(&board, &s, 0, 4000);
    assert_eq!(window.alike, 0, "of {} pictures", window.drawn);
    // 250 ms in and 125 ms out.
    assert!(window.drawn <= 25, "{} pictures", window.drawn);
}

#[test]
fn a_save_is_drawn_while_it_moves_and_not_while_it_stays_or_waits() {
    let card = Overlay {
        orbit: false,
        ..settings()
    };
    for (s, most) in [(settings(), 45), (card, 45), (drawer(), 80)] {
        let mut board = Board::new();
        let mut window = Sleeper::default();
        press(&mut board, &s, at(0));
        // Its star waits a second for the file.
        window.play(&board, &s, 0, 1000);
        save_answered(&mut board, &s, 1000);
        window.play(&board, &s, 1000, 6000);
        assert!(window.shown.is_none(), "it is gone");
        assert_eq!(window.alike, 0, "of {} pictures: {s:?}", window.drawn);
        assert!(window.drawn <= most, "{} pictures: {s:?}", window.drawn);
    }
}

#[test]
fn a_second_save_round_the_orbit_is_drawn_until_the_first_has_settled() {
    let s = settings();
    let mut board = Board::new();
    let mut window = Sleeper::default();
    save(&mut board, &s, 0, 300, "");
    window.play(&board, &s, 300, 2000);
    save(&mut board, &s, 2000, 300, "");
    window.play(&board, &s, 2300, 8000);
    assert!(window.shown.is_none(), "it is gone");
    assert_eq!(window.alike, 0, "of {} pictures", window.drawn);
}

/// A failed save's mark is there at once with reduced motion: a look at that very moment
/// shows it.
#[test]
fn a_failure_shows_at_the_moment_it_comes() {
    let tokens = Tokens::builtin();
    let s = drawer();
    let mut board = Board::new();
    let failed = OverlayEvent::SaveFailed(Failure::DiskFull);
    board.push(failed, None, at(1000), &tokens, &s, true);
    let mut window = Sleeper::default();
    while let Some(next) = board.next_change(window.seen, &tokens) {
        let frame = window.seen + Duration::from_millis(25);
        window.at(&board, next.max(frame).max(at(1000)), &s);
    }
}

/// Animation is switched off in Windows while the HUD stays: it leaves without moving.
#[test]
fn the_hud_leaves_as_motion_is_set_by_then() {
    let s = hud_settings();
    let leaves = |came: bool, left: bool| {
        let mut board = Board::new();
        board.hud(Some(Hud::Live), at(0), came);
        board.hud(None, at(5000), left);
        scene(&board, at(5060), &s)
    };
    assert_ne!(leaves(true, true), leaves(false, false));
    assert_eq!(leaves(false, true), leaves(true, true));
    assert_eq!(leaves(true, false), leaves(false, false));
}
