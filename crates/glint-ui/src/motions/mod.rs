//! Named motions: scripted, replayable sequences built from the motion primitives.
//! The motion lab replays them and `cargo xtask motion-sheet` films them.
//!
//! Each motion is a pure function of time: the same tokens and timestamp always give
//! the same [`Scene`]. Scripted inputs (a press, a retarget, the file being written)
//! happen at fixed times, so interruption and retargeting are filmed too.

mod card_to_player;
mod catch;
pub mod convergence;
mod export;
mod export_panel;
mod glint_pass;
mod intro;
mod island;
mod meter;
mod moment;
pub mod orbit;
mod page_pill;
mod panel;
mod pointer_light;
mod presence;
mod scene_pill;
mod segment_drop;

use std::time::Duration;

use glint_core::clock::Timestamp;
use glint_core::tokens::Tokens;
use serde::Serialize;

use crate::scene::Scene;

pub use card_to_player::{CardToPlayer, OpenVia, timeline_growth};
pub use catch::{Carry, Catch, CatchResult, Plan};
pub use export::{EXPORT_CUE, ExportSettle, Settle};
pub use export_panel::{ExportPanel, Opening};
pub use glint_pass::GlintPassMotion;
pub use intro::{INTRO_CUE, Intro, IntroFrame};
pub use island::{IslandComet, IslandOpen};
pub use meter::MeterFall;
pub use moment::{Front, GIVE_UP, Moment, MomentFrame, Place, Saved, Signature, Style};
pub use page_pill::PagePill;
pub use panel::PanelSpring;
pub use pointer_light::PointerLight;
pub use presence::Presence;
pub use scene_pill::ScenePill;
pub use segment_drop::SegmentDrop;

/// Motion tier.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum TierName {
    /// Near instant.
    Constant,
    /// One flourish.
    Common,
    /// Expressive.
    Rare,
}

/// A sound cue fired by a motion, and the key frame it must land on.
#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
pub struct CueMark {
    /// Cue name in `sfx.cue`.
    pub cue: &'static str,
    /// When the cue starts.
    pub start: Duration,
    /// The motion key frame the cue's impact must align with.
    pub keyframe: Duration,
}

/// A replayable, filmable motion.
pub trait NamedMotion: Send + Sync {
    /// Unique name, used by `motion-sheet <name>` and the lab.
    fn name(&self) -> &'static str;
    /// Its tier.
    fn tier(&self) -> TierName;
    /// Stage size in logical pixels.
    fn stage(&self) -> (f64, f64);
    /// How long to film or replay.
    fn length(&self, tokens: &Tokens) -> Duration;
    /// Cues it plays.
    fn cues(&self, tokens: &Tokens) -> Vec<CueMark>;
    /// Everything visible at `t` after the start.
    fn scene(&self, tokens: &Tokens, t: Duration) -> Scene;
    /// Whether this is the reduced-motion variant.
    fn reduced(&self) -> bool;
    /// Instants filmed by the motion sheet. Default: evenly spaced over the length,
    /// one frame per 40 ms, between 10 and 30 frames.
    fn sheet_times(&self, tokens: &Tokens) -> Vec<Duration> {
        let length = self.length(tokens);
        let frames = ((length.as_secs_f64() / 0.040).round() as u32).clamp(10, 30);
        uniform(Duration::ZERO, length, frames)
    }
}

/// `n` evenly spaced instants from `from` to `to`, both included.
pub(crate) fn uniform(from: Duration, to: Duration, n: u32) -> Vec<Duration> {
    let n = n.max(2);
    (0..n)
        .map(|i| from + (to.saturating_sub(from)).mul_f64(f64::from(i) / f64::from(n - 1)))
        .collect()
}

/// The intro's shape over time, for the app.
pub mod intro_frames {
    pub use super::intro::{Place, cap, cue_start, frame, items, keyframe, length, settled};
}

/// The export settle's shape over time, for the app.
pub mod export_settle {
    pub use super::export::{keyframe, length, settle};
}

/// The export panel's way in and out of its button, and a failed
/// export's ember on it, for the app.
pub mod export_opening {
    pub use super::export_panel::{Ember, ember, opening};
}

/// Every named motion, in lab order: signature first.
pub fn all() -> Vec<Box<dyn NamedMotion>> {
    vec![
        Box::new(Catch::new(CatchResult::Saved, false)),
        Box::new(Catch::new(CatchResult::Failed, false)),
        Box::new(Catch::new(CatchResult::Short, false)),
        Box::new(Catch::new(CatchResult::Saved, true)),
        Box::new(Signature::card(CatchResult::Saved, false)),
        Box::new(Signature::card(CatchResult::Failed, false)),
        Box::new(Signature::card(CatchResult::Saved, true)),
        Box::new(Signature::orbit(false)),
        Box::new(Signature::orbit(true)),
        Box::new(CardToPlayer::new(OpenVia::Pointer)),
        Box::new(CardToPlayer::new(OpenVia::Keyboard)),
        Box::new(CardToPlayer::new(OpenVia::Reduced)),
        Box::new(ExportSettle::new()),
        Box::new(ExportSettle::reduced()),
        Box::new(ExportPanel::new()),
        Box::new(ExportPanel::reduced()),
        Box::new(GlintPassMotion::full()),
        Box::new(GlintPassMotion::selection()),
        Box::new(GlintPassMotion::reduced()),
        Box::new(IslandComet::new()),
        Box::new(IslandComet::reduced()),
        Box::new(IslandOpen),
        Box::new(Intro::new()),
        Box::new(Intro::reduced()),
        Box::new(MeterFall),
        Box::new(PanelSpring),
        Box::new(ScenePill::new()),
        Box::new(ScenePill::reduced()),
        Box::new(PagePill::new()),
        Box::new(PagePill::reduced()),
        Box::new(SegmentDrop::new()),
        Box::new(SegmentDrop::reduced()),
        Box::new(PointerLight),
        Box::new(Presence::popover()),
        Box::new(Presence::popover_reduced()),
        Box::new(Presence::mark()),
        Box::new(Presence::readout()),
    ]
}

/// The motion called `name`.
pub fn find(name: &str) -> Option<Box<dyn NamedMotion>> {
    all().into_iter().find(|m| m.name() == name)
}

/// Converts an offset from the start into a timestamp.
pub(crate) fn at(t: Duration) -> Timestamp {
    Timestamp::ZERO + t
}

/// The time a cue's sound peaks: its first voice's onset plus attack.
pub fn cue_impact(tokens: &Tokens, cue: &str) -> Duration {
    let Some(cue) = tokens.sfx.cue.get(cue) else {
        return Duration::ZERO;
    };
    let tones = cue
        .tones
        .iter()
        .map(|t| tokens.beats(t.onset_beats).as_secs_f64() + t.attack_ms / 1000.0);
    let noises = cue
        .noises
        .iter()
        .map(|n| tokens.beats(n.onset_beats).as_secs_f64() + n.attack_ms / 1000.0);
    Duration::from_secs_f64(tones.chain(noises).fold(f64::INFINITY, f64::min).max(0.0))
}

/// Finds the first time in `0..=limit` (1 ms steps) at which `reached` turns true.
pub(crate) fn first_time(limit: Duration, mut reached: impl FnMut(Duration) -> bool) -> Duration {
    let steps = limit.as_millis() as u64;
    (0..=steps)
        .map(Duration::from_millis)
        .find(|t| reached(*t))
        .unwrap_or(limit)
}

#[cfg(test)]
mod tests {
    use super::{all, cue_impact};
    use glint_core::tokens::Tokens;
    use std::collections::BTreeSet;
    use std::time::Duration;

    #[test]
    fn names_are_unique() {
        let names: Vec<_> = all().iter().map(|m| m.name()).collect();
        let unique: BTreeSet<_> = names.iter().collect();
        assert_eq!(names.len(), unique.len(), "{names:?}");
    }

    #[test]
    fn every_cue_lands_within_10_ms_of_its_key_frame() {
        let tokens = Tokens::builtin();
        for motion in all() {
            for mark in motion.cues(&tokens) {
                assert!(
                    tokens.sfx.cue.contains_key(mark.cue),
                    "{}: {}",
                    motion.name(),
                    mark.cue
                );
                let impact = mark.start + cue_impact(&tokens, mark.cue);
                let offset = impact.as_secs_f64() - mark.keyframe.as_secs_f64();
                assert!(
                    offset.abs() <= 0.010,
                    "{}: {} impact {:.1} ms from key frame",
                    motion.name(),
                    mark.cue,
                    offset * 1000.0
                );
            }
        }
    }

    #[test]
    fn common_and_rare_motions_have_cues_except_the_shared_glint_and_demo_panel() {
        let tokens = Tokens::builtin();
        for motion in all() {
            // Constant motions (the meters) play too often to sound.
            let exempt = motion.name().starts_with("glint-pass")
                || motion.name() == "panel-spring"
                || motion.tier() == super::TierName::Constant;
            if !exempt {
                assert!(
                    !motion.cues(&tokens).is_empty(),
                    "{} has no cue",
                    motion.name()
                );
            }
        }
    }

    #[test]
    fn scenes_are_deterministic() {
        let tokens = Tokens::builtin();
        for motion in all() {
            let t = Duration::from_millis(137);
            assert_eq!(
                motion.scene(&tokens, t),
                motion.scene(&tokens, t),
                "{}",
                motion.name()
            );
        }
    }
}
