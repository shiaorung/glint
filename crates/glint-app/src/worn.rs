//! The theme's colors on their way: a theme chosen does not snap, every color glides
//! from what shows to what it will be. Pure; the shell puts what it says into the
//! tokens each frame is drawn from, so everything drawn follows at once.

use glint_core::clock::Timestamp;
use glint_core::config::ThemeName;
use glint_core::tokens::{Themed, Tokens};

/// The theme shown, and the way to it.
#[derive(Clone, Debug, Default)]
pub struct Worn {
    /// The theme shown or on its way in; `None` before the first frame.
    theme: Option<ThemeName>,
    /// The colors left, and when.
    from: Option<(Themed, Timestamp)>,
}

impl Worn {
    /// What `tokens`, in the colors shown now, wear at `now` with `theme` chosen;
    /// `None` when that is what they are in. A theme chosen on the way to another
    /// goes on from the colors shown.
    pub fn frame(
        &mut self,
        theme: ThemeName,
        reduced: bool,
        tokens: &Tokens,
        now: Timestamp,
    ) -> Option<Themed> {
        let to = tokens.themed(theme);
        if self.theme != Some(theme) {
            // The first is there from the start.
            let first = self.theme.replace(theme).is_none();
            self.from = (!first).then(|| (tokens.worn(), now));
            if first {
                return Some(to);
            }
        }
        let (from, at) = self.from?;
        let beats = if reduced {
            tokens.motion.reduced.fade_beats
        } else {
            tokens.motion.look.glide_beats
        };
        let k = now.saturating_since(at).as_secs_f64() / tokens.beats(beats).as_secs_f64();
        if k >= 1.0 {
            self.from = None;
            return Some(to);
        }
        Some(from.toward(&to, tokens.easing.standard.ease(k)))
    }

    /// Whether the colors are on their way.
    pub fn moving(&self) -> bool {
        self.from.is_some()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_theme_chosen_glides_in_from_the_colors_shown() {
        let mut tokens = Tokens::builtin();
        let mut worn = Worn::default();
        let at = |ms: u64| Timestamp::from_nanos(ms * 1_000_000);
        // The first is there at once.
        let first = worn.frame(ThemeName::Ice, false, &tokens, at(0));
        assert_eq!(first, Some(tokens.themed(ThemeName::Ice)));
        tokens.wear(&first.unwrap());
        assert!(!worn.moving());
        assert_eq!(worn.frame(ThemeName::Ice, false, &tokens, at(9)), None);
        // Another comes in from it, and a third from halfway there: no jump.
        let mut last = tokens.worn();
        let mut widest = 0;
        for (theme, times) in [(ThemeName::Ember, 100..200), (ThemeName::Violet, 200..1200)] {
            for ms in times.step_by(8) {
                let Some(colors) = worn.frame(theme, false, &tokens, at(ms)) else {
                    continue;
                };
                for (a, b) in [
                    (last.dark.bg, colors.dark.bg),
                    (last.dark.accent, colors.dark.accent),
                    (last.light.accent, colors.light.accent),
                ] {
                    widest = widest.max(a.r.abs_diff(b.r)).max(a.b.abs_diff(b.b));
                }
                tokens.wear(&colors);
                last = colors;
            }
        }
        assert!(widest > 0 && widest < 24, "a step of {widest}");
        assert_eq!(last, tokens.themed(ThemeName::Violet));
        assert!(!worn.moving());
    }
}
