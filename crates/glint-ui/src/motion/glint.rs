//! The glint pass: one specular highlight crossing a panel once.
//! At most one per panel; a new trigger replaces the running one, because
//! the newest change is the one worth pointing at.

use std::time::Duration;

use glint_core::clock::Timestamp;
use glint_core::tokens::Tokens;

use super::tween::bell;

/// Which pass to play.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GlintKind {
    /// Apply, new item, save, export: one beat.
    Full,
    /// Selection change: the shortest variant.
    Selection,
}

/// What a renderer draws for a glint at one instant.
#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize)]
pub struct GlintSample {
    /// Band center along the panel diagonal: 0 is the top-left corner, 1 the
    /// bottom-right. Fixed at 0.5 for the reduced variant.
    pub position: f64,
    /// Added light, 0 to the `intensity` token.
    pub intensity: f64,
    /// Band width, fraction of the diagonal.
    pub width: f64,
    /// Tilt from vertical, degrees.
    pub angle_deg: f64,
    /// Accent mixed over white, 0 to 1.
    pub tint: f64,
}

/// One panel's glint slot.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Glint {
    running: Option<Run>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct Run {
    start: Timestamp,
    kind: GlintKind,
    reduced: bool,
}

impl Glint {
    /// Starts a pass at `now`, replacing any running pass.
    pub fn trigger(&mut self, now: Timestamp, kind: GlintKind, reduced: bool) {
        self.running = Some(Run {
            start: now,
            kind,
            reduced,
        });
    }

    /// How long a pass of `kind` lasts.
    pub fn duration(tokens: &Tokens, kind: GlintKind, reduced: bool) -> Duration {
        let g = &tokens.motion.glint_pass;
        let beats = match (reduced, kind) {
            (true, _) => g.reduced_beats,
            (false, GlintKind::Full) => g.beats,
            (false, GlintKind::Selection) => g.shortest_beats,
        };
        tokens.beats(beats)
    }

    /// Whether a pass is still visible at `now`.
    pub fn is_active(&self, tokens: &Tokens, now: Timestamp) -> bool {
        self.sample(tokens, now).is_some()
    }

    /// The highlight at `now`, or `None` when no pass is visible.
    pub fn sample(&self, tokens: &Tokens, now: Timestamp) -> Option<GlintSample> {
        let run = self.running?;
        let duration = Self::duration(tokens, run.kind, run.reduced);
        let elapsed = now.saturating_since(run.start);
        if now < run.start || elapsed >= duration || duration.is_zero() {
            return None;
        }
        let p = elapsed.as_secs_f64() / duration.as_secs_f64();
        let g = &tokens.motion.glint_pass;
        let width = match run.kind {
            GlintKind::Full => g.width,
            GlintKind::Selection => g.width * g.selection_width,
        };
        let (position, intensity) = if run.reduced {
            // No travel: a soft fade of light across the whole panel.
            (0.5, g.intensity * bell(p) * g.reduced_intensity)
        } else {
            // Travel from fully off one corner to fully off the other.
            // Light follows travel: brightest mid-panel, gone as it leaves the far corner.
            let eased = tokens.ease(g.easing).ease(p);
            let position = -width + eased * (1.0 + 2.0 * width);
            (position, g.intensity * bell(eased))
        };
        Some(GlintSample {
            position,
            intensity,
            width: if run.reduced { 1.0 } else { width },
            angle_deg: g.angle_deg,
            tint: g.tint,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::{Glint, GlintKind};
    use glint_core::clock::Timestamp;
    use glint_core::tokens::Tokens;
    use std::time::Duration;

    #[test]
    fn full_pass_crosses_once_in_one_beat() {
        let tokens = Tokens::builtin();
        let mut glint = Glint::default();
        glint.trigger(Timestamp::ZERO, GlintKind::Full, false);
        let early = glint
            .sample(&tokens, Timestamp::from_nanos(10_000_000))
            .unwrap();
        let late = glint
            .sample(&tokens, Timestamp::from_nanos(450_000_000))
            .unwrap();
        assert!(early.position < late.position);
        let end = Timestamp::ZERO + tokens.beats(1.0);
        assert!(glint.sample(&tokens, end).is_none(), "never loops");
    }

    #[test]
    fn retrigger_replaces_the_running_pass() {
        let tokens = Tokens::builtin();
        let mut glint = Glint::default();
        glint.trigger(Timestamp::ZERO, GlintKind::Full, false);
        let later = Timestamp::ZERO + Duration::from_millis(300);
        glint.trigger(later, GlintKind::Selection, false);
        let s = glint.sample(&tokens, later).unwrap();
        assert!(s.position < 0.0, "starts again from the first corner");
        assert!(!glint.is_active(&tokens, later + tokens.beats(0.25)));
    }

    #[test]
    fn reduced_pass_does_not_travel() {
        let tokens = Tokens::builtin();
        let mut glint = Glint::default();
        glint.trigger(Timestamp::ZERO, GlintKind::Full, true);
        for ms in [20u64, 120, 220] {
            let s = glint
                .sample(&tokens, Timestamp::from_nanos(ms * 1_000_000))
                .unwrap();
            assert_eq!(s.position, 0.5);
        }
    }
}
