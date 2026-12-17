//! Segmented controls' choice as a drop of glass: when another part is
//! chosen, by the pointer, a key or a setting arriving from elsewhere, the accent
//! stretches from the part it was on to the new one and settles. A selection: the
//! constant tier's spring (`motion.liquid.segment`). Decisions only: the time comes
//! in as `now`.

use glint_core::clock::Timestamp;
use glint_core::tokens::Tokens;
use glint_ui::pill::Pill;

use crate::view::Target;

/// What a segmented control's accent shows at one moment.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Drop {
    /// A drop from its back's part to its front's (part indices, between while it
    /// moves).
    Span(f64, f64),
    /// With reduced motion: fading from part `from` to the chosen one, `k` of the
    /// way (0 to 1).
    Fade {
        /// The part it fades from.
        from: f64,
        /// How far, 0 to 1.
        k: f64,
    },
}

/// One control: its first part names it.
#[derive(Clone, Copy, Debug)]
struct Group {
    key: Target,
    on: Option<usize>,
    pill: Pill,
}

/// Every segmented control seen, each with its drop.
#[derive(Clone, Debug, Default)]
pub struct Segmented {
    groups: Vec<Group>,
}

impl Segmented {
    /// The control named `key` has part `on` chosen at `now`: a change from the
    /// part it had sets its drop off. The first sight of a control only notes it.
    pub fn watch(
        &mut self,
        key: Target,
        on: Option<usize>,
        now: Timestamp,
        tokens: &Tokens,
        reduced: bool,
    ) {
        let Some(group) = self.groups.iter_mut().find(|g| g.key == key) else {
            self.groups.push(Group {
                key,
                on,
                pill: Pill::default(),
            });
            return;
        };
        if group.on == on {
            return;
        }
        if let (Some(was), Some(to)) = (group.on, on) {
            let spring = tokens.motion.liquid.segment;
            let at = group.pill.span(was as f64, now, tokens).1;
            group.pill.go(at, to as f64, now, spring, tokens, reduced);
        } else {
            group.pill.stop();
        }
        group.on = on;
    }

    /// What the control named `key`, with part `on` chosen, shows at `now`.
    pub fn drop(&self, key: Target, on: usize, now: Timestamp, tokens: &Tokens) -> Drop {
        let pill = self
            .groups
            .iter()
            .find(|g| g.key == key)
            .map(|g| g.pill)
            .unwrap_or_default();
        if let Some((from, k)) = pill.fading(tokens, now) {
            Drop::Fade { from, k }
        } else {
            let (back, front) = pill.span(on as f64, now, tokens);
            Drop::Span(back, front)
        }
    }

    /// Once a frame: settled drops rest.
    pub fn tick(&mut self, tokens: &Tokens, now: Timestamp) {
        for g in &mut self.groups {
            g.pill.tick(tokens, now);
        }
    }

    /// Whether any drop moves at `now`.
    pub fn moving(&self, tokens: &Tokens, now: Timestamp) -> bool {
        self.groups.iter().any(|g| g.pill.moving(tokens, now))
    }
}

#[cfg(test)]
mod tests {
    use super::{Drop, Segmented};
    use crate::view::Target;
    use glint_core::clock::Timestamp;
    use glint_core::config::CaptureMode;
    use glint_core::tokens::Tokens;

    fn ms(n: u64) -> Timestamp {
        Timestamp::from_nanos(n * 1_000_000)
    }

    #[test]
    fn a_new_choice_stretches_across_and_settles_in_the_constant_tier() {
        let tokens = Tokens::builtin();
        let key = Target::Mode(CaptureMode::Window);
        let mut s = Segmented::default();
        s.watch(key, Some(0), ms(0), &tokens, false);
        assert_eq!(
            s.drop(key, 0, ms(0), &tokens),
            Drop::Span(0.0, 0.0),
            "first sight"
        );
        assert!(!s.moving(&tokens, ms(0)));
        s.watch(key, Some(1), ms(10), &tokens, false);
        let Drop::Span(back, front) = s.drop(key, 1, ms(40), &tokens) else {
            panic!("a span");
        };
        assert!(front > back && front > 0.0 && back < 1.0, "{back} {front}");
        // Settled when the control's own spring alone would be: the front is faster.
        let mut own = glint_ui::motion::Spring::new(
            tokens.spring(tokens.motion.liquid.segment),
            glint_ui::motion::Rest::UNIT,
            0.0,
        );
        own.retarget(ms(10), 1.0);
        let end = (10..2_000)
            .map(ms)
            .find(|t| own.is_settled(*t))
            .expect("it settles");
        s.tick(&tokens, end);
        assert!(!s.moving(&tokens, end));
        assert_eq!(s.drop(key, 1, end, &tokens), Drop::Span(1.0, 1.0));
    }

    #[test]
    fn reduced_it_fades_across() {
        let tokens = Tokens::builtin();
        let key = Target::Mode(CaptureMode::Window);
        let mut s = Segmented::default();
        s.watch(key, Some(1), ms(0), &tokens, true);
        s.watch(key, Some(0), ms(0), &tokens, true);
        assert!(matches!(s.drop(key, 0, ms(1), &tokens), Drop::Fade { from, .. } if from == 1.0));
    }
}
