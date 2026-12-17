//! Property tests for the overlay's board: random scripts of events, HUD
//! readings, the interact keys and the pointer, checked against the rules the
//! overlay's fixes set. Seeds are fixed; time is a number; nothing is drawn.

use glint_core::clock::Timestamp;
use glint_core::config::Overlay;
use glint_core::events::{Hud, OverlayEvent};
use glint_core::ipc::Failure;
use glint_core::tokens::Tokens;
use glint_overlay::board::{Board, SAVE_TIMEOUT};
use glint_ui::text::Fonts;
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

fn event(i: u8) -> OverlayEvent {
    match i % 12 {
        0 => OverlayEvent::Armed {
            game: "Game".into(),
        },
        1 => OverlayEvent::BufferReady { seconds: 30 },
        2 => OverlayEvent::SavePressed {
            requested_ms: 30_000,
            held_ms: 20_000,
        },
        3 => OverlayEvent::Saved {
            duration_ms: 20_000,
            requested_ms: 30_000,
            thumbnail: String::new(),
            clip: "clip.mp4".into(),
            game: "Game".into(),
        },
        4 => OverlayEvent::SaveFailed(Failure::DiskFull),
        5 => OverlayEvent::WrongTarget {
            focused: "Other.exe".into(),
            key: "Alt+F10".into(),
        },
        6 => OverlayEvent::DisplayOffer {
            game: "Game".into(),
            key: "Alt+F10".into(),
        },
        7 => OverlayEvent::MicMuted(true),
        8 => OverlayEvent::SilentTrack,
        9 => OverlayEvent::LowDisk { free_gb: 2 },
        10 => OverlayEvent::DroppedFrames { count: 12 },
        _ => OverlayEvent::Stalled,
    }
}

/// One thing that happens to the overlay.
#[derive(Clone, Debug)]
enum Step {
    Event(u8),
    Hud(Option<bool>),
    Hold,
    Release,
    Point(Option<(f64, f64)>),
    Wait(u64),
}

fn step(events: bool) -> impl Strategy<Value = Step> {
    let weight = if events { 3 } else { 0 };
    prop_oneof![
        weight => any::<u8>().prop_map(Step::Event),
        2 => prop::option::of(any::<bool>()).prop_map(Step::Hud),
        1 => Just(Step::Hold),
        1 => Just(Step::Release),
        1 => prop::option::of((0.0f64..800.0, 0.0f64..800.0)).prop_map(Step::Point),
        4 => (1u64..3000).prop_map(Step::Wait),
    ]
}

/// Plays `steps`, calling `check` after each with the board and the time.
fn play(
    steps: &[Step],
    reduced: bool,
    mut check: impl FnMut(&Board, Timestamp, &Tokens, &Overlay, &mut Fonts) -> Result<(), TestCaseError>,
) -> Result<(Board, Timestamp), TestCaseError> {
    let tokens = Tokens::builtin();
    let settings = Overlay::default();
    let mut fonts = Fonts::embedded();
    let mut board = Board::new();
    let mut ms = 1_000u64;
    for s in steps {
        let now = Timestamp::from_nanos(ms * 1_000_000);
        match s {
            Step::Event(i) => board.push(event(*i), None, now, &tokens, &settings, reduced),
            Step::Hud(reading) => {
                let hud = reading.map(|trouble| if trouble { Hud::Trouble } else { Hud::Live });
                board.hud(hud, now, reduced);
            }
            Step::Hold => board.hold(now, &tokens),
            Step::Release => board.release(now, &tokens),
            Step::Point(p) => board.point(*p, now, &tokens, &settings, &mut fonts),
            Step::Wait(d) => ms += d,
        }
        let now = Timestamp::from_nanos(ms * 1_000_000);
        board.prune(now, &tokens);
        check(&board, now, &tokens, &settings, &mut fonts)?;
    }
    Ok((board, Timestamp::from_nanos(ms * 1_000_000)))
}

proptest! {
    #![proptest_config(config(96))]

    /// 397fd65, f52cbf6: the HUD alone takes no clicks. With only the HUD's
    /// readings, the keys and the pointer, nothing on the overlay ever answers a
    /// click, so holding the keys over it leaves every click to the game.
    #[test]
    fn the_hud_alone_takes_no_clicks(steps in prop::collection::vec(step(false), 1..40)) {
        play(&steps, false, |board, now, tokens, settings, fonts| {
            prop_assert!(!board.interactive(now, tokens));
            prop_assert!(board.regions(now, tokens, settings, fonts).is_empty());
            Ok(())
        })?;
    }

    /// Whatever answers a click makes the overlay interactive: a chip or the card
    /// that can be clicked is never left behind a click-through window.
    ///
    /// Counterexample to the converse, "interactive only while something answers":
    /// the board says it is interactive with no region to click on a
    /// chip's first frame (its presence is still 0; found here). By reading
    /// `board.rs`, the same holds while a save runs (the catch shows, but its card
    /// takes a click only once the clip is written) and while a chip pushed out or
    /// clicked away leaves. With the keys held the window then
    /// drops `WS_EX_TRANSPARENT` and answers `HTTRANSPARENT` there; whether such a
    /// click reaches the game was not verified (Windows only).
    #[test]
    fn whatever_answers_a_click_makes_the_overlay_interactive(
        steps in prop::collection::vec(step(true), 1..40),
        reduced in any::<bool>(),
    ) {
        play(&steps, reduced, |board, now, tokens, settings, fonts| {
            if !board.regions(now, tokens, settings, fonts).is_empty() {
                prop_assert!(board.interactive(now, tokens), "a region behind a click-through window");
            }
            Ok(())
        })?;
    }

    /// Everything shown leaves on its own: once the keys are up and the HUD is
    /// off, the board falls idle and still within the longest stay, so the
    /// overlay stops drawing over the game.
    #[test]
    fn everything_shown_leaves_on_its_own(
        steps in prop::collection::vec(step(true), 1..40),
        reduced in any::<bool>(),
    ) {
        let (mut board, now) = play(&steps, reduced, |_, _, _, _, _| Ok(()))?;
        let tokens = Tokens::builtin();
        board.release(now, &tokens);
        board.hud(None, now, reduced);
        let settings = Overlay::default();
        let later = now
            + std::time::Duration::from_secs_f32(settings.seconds.max(0.1))
            + SAVE_TIMEOUT
            + std::time::Duration::from_secs(10);
        board.prune(later, &tokens);
        prop_assert!(board.idle(later, &tokens), "still shown at {:?}", later);
        prop_assert!(!board.animating(later, &tokens), "still moving at {:?}", later);
    }
}
