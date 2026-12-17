//! The overlay's live preview, pure: the overlay page's sample
//! played on the overlay itself, as over a game, event by event with each one's cue.
//!
//! - **A sample, never an event.** It leaves only as [`Effect::Cue`],
//!   [`Effect::Overlay`], [`Effect::Hud`] and the timer that paces it: nothing is
//!   saved, written, scanned, filed, answered as a save or signalled, and its card
//!   reveals no clip.
//! - **Only what shows.** An event switched off is left out, seen and heard, as the
//!   page's picture leaves it out. Switched off while it plays, what is still to
//!   come stays away; Show switched off lets the rest go.
//! - **Pressed again while it plays**, it plays on: none starts until all it showed
//!   has left (the machine asks [`Preview::playing`]).
//! - **A real save takes the overlay over**: what the preview still had to show is
//!   let go, so its card never lands on a real save's catch.

use std::collections::VecDeque;
use std::time::Duration;

use glint_core::clock::Timestamp;
use glint_core::config::Overlay;
use glint_core::events::Hud;
use glint_overlay::preview::Step;

use super::machine::{Effect, Timer};

/// The preview playing, if one is.
#[derive(Clone, Debug, Default)]
pub struct Preview {
    /// Counts the previews started and let go: a timer of an older one is ignored.
    generation: u64,
    run: Option<Run>,
}

#[derive(Clone, Debug)]
struct Run {
    started: Timestamp,
    /// What is still to show.
    steps: VecDeque<Step>,
    /// What it showed starts to leave: the HUD's light it lit goes with it.
    ends: Timestamp,
    /// And has left.
    over: Timestamp,
    /// It lit the HUD and has not put it out.
    lit: bool,
}

impl Preview {
    /// Whether one plays at `now`: something it showed has not yet left.
    pub fn playing(&self, now: Timestamp) -> bool {
        self.run.as_ref().is_some_and(|r| now < r.over)
    }

    /// Plays `steps` from `now`, each staying as long as `overlay` says and leaving
    /// over `leave`, with the HUD's live light while they show when `light`. What is
    /// due shows at once; the rest is timed.
    pub fn start(
        &mut self,
        now: Timestamp,
        steps: Vec<Step>,
        overlay: &Overlay,
        leave: Duration,
        light: bool,
        out: &mut Vec<Effect>,
    ) {
        let last = steps.last().map_or(Duration::ZERO, |s| s.after);
        let ends = now + last + Duration::from_secs_f32(overlay.seconds.max(0.1));
        self.generation += 1;
        self.run = Some(Run {
            started: now,
            steps: steps.into(),
            ends,
            over: ends + leave,
            lit: light,
        });
        if light {
            out.push(Effect::Hud(Some(Hud::Live)));
        }
        self.play(now, overlay, None, out);
    }

    /// Timer `generation` is due at `now`: shows what is due, if `overlay` shows
    /// it, and times what comes next. `shown` is what the HUD shows of the game's
    /// own: the light the preview lit is put out only if nothing else lit it since.
    pub fn due(
        &mut self,
        generation: u64,
        now: Timestamp,
        overlay: &Overlay,
        shown: Option<Hud>,
        out: &mut Vec<Effect>,
    ) {
        if generation == self.generation {
            self.play(now, overlay, shown, out);
        }
    }

    /// The overlay's settings changed: Show off lets the rest go, and the HUD off
    /// puts out the light the preview lit.
    pub fn follow(&mut self, overlay: &Overlay, shown: Option<Hud>, out: &mut Vec<Effect>) {
        if !overlay.enabled {
            self.stop(shown, out);
        } else if let Some(run) = &mut self.run
            && run.lit
            && !overlay.hud
        {
            run.lit = false;
            put_out(shown, out);
        }
    }

    /// Lets go of what is still to come (a real save takes the overlay over), and
    /// of the HUD's light it lit.
    pub fn stop(&mut self, shown: Option<Hud>, out: &mut Vec<Effect>) {
        if let Some(run) = self.run.take() {
            self.generation += 1;
            if run.lit {
                put_out(shown, out);
            }
        }
    }

    fn play(
        &mut self,
        now: Timestamp,
        overlay: &Overlay,
        shown: Option<Hud>,
        out: &mut Vec<Effect>,
    ) {
        let Some(run) = &mut self.run else {
            return;
        };
        while let Some(step) = run.steps.pop_front() {
            if run.started + step.after > now {
                run.steps.push_front(step);
                break;
            }
            if overlay.shows(step.event.name()) {
                out.push(Effect::Cue(step.event.cue()));
                out.push(Effect::Overlay(step.event));
            }
        }
        if run.lit && now >= run.ends {
            run.lit = false;
            put_out(shown, out);
        }
        let next = run
            .steps
            .front()
            .map(|s| run.started + s.after)
            .or(run.lit.then_some(run.ends));
        if let Some(at) = next {
            out.push(Effect::Schedule {
                after: at.saturating_since(now),
                timer: Timer::Preview(self.generation),
            });
        }
    }
}

/// Puts out the HUD's light the preview lit, unless the game's own shows now.
fn put_out(shown: Option<Hud>, out: &mut Vec<Effect>) {
    if shown.is_none() {
        out.push(Effect::Hud(None));
    }
}
