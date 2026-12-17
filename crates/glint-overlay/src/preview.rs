//! The overlay as System's overlay page shows it: the real
//! [`Board`], settled, with a sample of what it shows. The page draws it as the
//! overlay window does, at the overlay display's own scale, so its parts are the
//! size they will be over the game. The same sample, event by event at its
//! [`Pace`], is what the page's play button shows on the overlay itself.

use std::time::Duration;

use glint_core::clock::Timestamp;
use glint_core::config::Overlay;
use glint_core::events::{Hud, OverlayEvent};
use glint_core::tokens::Tokens;
use glint_ui::scene::Picture;

use crate::board::Board;

/// How long every sample event stays: far past [`SETTLED`], so nothing leaves.
const STAY_SECONDS: f32 = 60.0;
/// When the sample is drawn, after its events: long past every entrance.
const SETTLED: Duration = Duration::from_secs(10);
/// Most chips the sample shows, so the catch and the HUD keep the room.
const CHIPS: usize = 2;
/// Clips saved before the sample's, round the orbit, so the page shows what it does.
const HISTORY: u64 = 2;
/// The sample's numbers: what a busy game might show.
const LOW_DISK_GB: u32 = 12;
const DROPPED: u32 = 3;

/// What the sample shows: the game, the save's length and the card's picture.
#[derive(Clone, Debug, Default)]
pub struct Sample {
    /// The game's name, on the card's caption and the Armed chip.
    pub game: String,
    /// The save's length, seconds.
    pub seconds: u32,
    /// The written clip's card: the game's frame.
    pub thumbnail: Option<Picture>,
}

/// When the sample's events come, from the tokens.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Pace {
    /// The clip is written this long after the press, as the catch's demo writes it
    /// (`motion.catch.result_beats`).
    pub written: Duration,
    /// Each chip comes this long after what came before (`overlay.preview_beats`).
    pub gap: Duration,
    /// What shows leaves over this long once its stay is over
    /// (`motion.catch.exit_beats`).
    pub leave: Duration,
}

impl Pace {
    /// The pace `tokens` set.
    pub fn of(tokens: &Tokens) -> Self {
        Self {
            written: tokens.beats(tokens.motion.catch.result_beats),
            gap: tokens.beats(tokens.overlay.preview_beats),
            leave: tokens.beats(tokens.motion.catch.exit_beats),
        }
    }
}

/// One event of the sample and when it comes.
#[derive(Clone, Debug, PartialEq)]
pub struct Step {
    /// After the sample starts.
    pub after: Duration,
    /// What shows, with its cue.
    pub event: OverlayEvent,
}

/// The sample's events in the order they come, each only if `settings` shows it: a
/// save of `seconds` from `game` (pressed at once, written at `pace.written`, its
/// card the picture in the file `frame`, none if empty), then the first two shown of
/// Armed, Ready, Low disk, Mic muted and Dropped frames, `pace.gap` apart (Wrong
/// window would need another app's name). The newest sits nearest the corner, so
/// the first comes last.
pub fn steps(settings: &Overlay, game: &str, seconds: u32, frame: &str, pace: Pace) -> Vec<Step> {
    let mut steps = Vec::new();
    let mut at = Duration::ZERO;
    let ms = u64::from(seconds) * 1000;
    if settings.shows("saved") {
        let pressed = OverlayEvent::SavePressed {
            requested_ms: ms,
            held_ms: ms,
        };
        if settings.shows(pressed.name()) {
            steps.push(Step {
                after: at,
                event: pressed,
            });
        }
        at += pace.written;
        steps.push(Step {
            after: at,
            event: OverlayEvent::Saved {
                duration_ms: ms,
                requested_ms: ms,
                thumbnail: frame.to_owned(),
                clip: String::new(),
                game: game.to_owned(),
            },
        });
        at += pace.gap;
    }
    let chips = [
        OverlayEvent::Armed {
            game: game.to_owned(),
        },
        OverlayEvent::BufferReady { seconds },
        OverlayEvent::LowDisk {
            free_gb: LOW_DISK_GB,
        },
        OverlayEvent::MicMuted(true),
        OverlayEvent::DroppedFrames { count: DROPPED },
    ];
    let first: Vec<OverlayEvent> = chips
        .into_iter()
        .filter(|e| settings.shows(e.name()))
        .take(CHIPS)
        .collect();
    for event in first.into_iter().rev() {
        steps.push(Step { after: at, event });
        at += pace.gap;
    }
    steps
}

/// The settings the sample is drawn with: `settings`, on even with the overlay
/// off (the page keeps it in view, dimmed), with a stay nothing outlasts.
pub fn shown(settings: &Overlay) -> Overlay {
    Overlay {
        enabled: true,
        seconds: STAY_SECONDS,
        ..settings.clone()
    }
}

/// The board showing `sample` with `settings`: the HUD when on, and the sample's
/// [`steps`] at their pace; round the orbit, after [`HISTORY`] earlier saves of the
/// same frame. Returns it, the moment to draw it at, and the settings to draw it
/// with (the same, with a stay nothing outlasts).
pub fn sample(settings: &Overlay, sample: Sample, tokens: &Tokens) -> (Board, Timestamp, Overlay) {
    let shown = shown(settings);
    let pace = Pace::of(tokens);
    let mut board = Board::new();
    let mut start = Timestamp::from_nanos(0);
    if shown.hud {
        board.hud(Some(Hud::Live), start, false);
    }
    if shown.orbit && shown.shows("saved") {
        let ms = u64::from(sample.seconds) * 1000;
        for _ in 0..HISTORY {
            let saved = OverlayEvent::Saved {
                duration_ms: ms,
                requested_ms: ms,
                thumbnail: String::new(),
                clip: String::new(),
                game: sample.game.clone(),
            };
            board.push(
                saved,
                sample.thumbnail.clone(),
                start,
                tokens,
                &shown,
                false,
            );
            start = start + pace.gap;
        }
    }
    let mut picture = sample.thumbnail;
    for step in steps(&shown, &sample.game, sample.seconds, "", pace) {
        let card = matches!(step.event, OverlayEvent::Saved { .. })
            .then(|| picture.take())
            .flatten();
        board.push(step.event, card, start + step.after, tokens, &shown, false);
    }
    (board, start + SETTLED, shown)
}
