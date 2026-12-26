//! The magnet: a source the snap takes glides
//! onto its line on a tiny spring from where the hand put it, and off it the same
//! way when the hand pulls it free; dragged free, it follows the hand exactly.
//!
//! Pure: each drag step's snapped and free box and the time come in; how far the
//! drawn box is from the snapped one goes out.

use glint_core::clock::Timestamp;
use glint_core::scene::{Layer, PxRect};
use glint_core::tokens::Tokens;
use glint_ui::motion::{Rest, Spring};

/// Where a dragged source is drawn, against where it is.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Magnet {
    /// The source and its box's left, top, width and height as drawn less as they
    /// are, frame px, each on its spring.
    glide: Option<(usize, [Spring; 4])>,
    /// The line holding each side at the last step, or none (free).
    held: [Option<f32>; 4],
    /// The snapped box less the free box at the last step.
    pull: [f32; 4],
}

fn sides(r: PxRect) -> [f32; 4] {
    [r.x, r.y, r.w, r.h]
}

impl Magnet {
    /// A drag step on source `index` at `now`: `snapped` is where it is, `free` where
    /// the hand alone puts it. A side the snap takes, lets go or moves to another
    /// line glides on from where it was drawn; one the snap keeps, or that stays
    /// free, is left as it is. With `reduced` motion, at once.
    pub fn step(
        &mut self,
        index: usize,
        (snapped, free): (PxRect, PxRect),
        now: Timestamp,
        tokens: &Tokens,
        reduced: bool,
    ) {
        let (s, f) = (sides(snapped), sides(free));
        let pull: [f32; 4] = std::array::from_fn(|i| s[i] - f[i]);
        let held: [Option<f32>; 4] =
            std::array::from_fn(|i| (pull[i].abs() > 1e-3).then_some(s[i]));
        self.glides(index, tokens);
        if let Some((_, springs)) = self.glide.as_mut() {
            for (i, spring) in springs.iter_mut().enumerate() {
                if held[i] == self.held[i] {
                    continue;
                }
                if reduced {
                    spring.snap(now, 0.0);
                } else {
                    let from = spring.value(now) - f64::from(pull[i] - self.pull[i]);
                    spring.snap(now, from);
                    spring.retarget(now, 0.0);
                }
            }
        }
        self.held = held;
        self.pull = pull;
    }

    /// `index`'s own springs, at rest unless they are its already.
    fn glides(&mut self, index: usize, tokens: &Tokens) {
        if self.glide.as_ref().is_none_or(|(i, _)| *i != index) {
            let params = tokens.spring(tokens.studio.snap_spring);
            let rest = || Spring::new(params, Rest::PIXELS, 0.0);
            self.glide = Some((index, std::array::from_fn(|_| rest())));
        }
    }

    /// The drag of source `index` was called off: it was at `from`, it is back at
    /// `to`, and it glides there from where it was drawn. With `reduced` motion, at
    /// once.
    pub fn home(
        &mut self,
        index: usize,
        (from, to): (PxRect, PxRect),
        now: Timestamp,
        tokens: &Tokens,
        reduced: bool,
    ) {
        self.glides(index, tokens);
        let (from, to) = (sides(from), sides(to));
        for (i, spring) in self.glide.iter_mut().flat_map(|(_, s)| s).enumerate() {
            let off = spring.value(now) + f64::from(from[i] - to[i]);
            spring.snap(now, if reduced { 0.0 } else { off });
            spring.retarget(now, 0.0);
        }
        self.let_go();
    }

    /// No drag is under way: what glides goes on to rest, and the next drag starts
    /// free.
    pub fn let_go(&mut self) {
        self.held = [None; 4];
        self.pull = [0.0; 4];
    }

    /// `layer` as drawn at `now`: its box and what it shows moved and sized as far
    /// as its glide has yet to go.
    pub fn drawn(&self, mut layer: Layer, now: Timestamp) -> Layer {
        let Some((index, springs)) = &self.glide else {
            return layer;
        };
        if *index != layer.index {
            return layer;
        }
        let o = springs.each_ref().map(|s| s.value(now) as f32);
        if o == [0.0; 4] {
            return layer;
        }
        let b = layer.boxed;
        let to = PxRect::new(
            b.x + o[0],
            b.y + o[1],
            (b.w + o[2]).max(1.0),
            (b.h + o[3]).max(1.0),
        );
        let (kx, ky) = (to.w / b.w.max(1e-3), to.h / b.h.max(1e-3));
        let d = layer.dest;
        layer.dest = PxRect::new(
            to.x + (d.x - b.x) * kx,
            to.y + (d.y - b.y) * ky,
            d.w * kx,
            d.h * ky,
        );
        layer.boxed = to;
        layer
    }

    /// Whether a glide is still moving at `now`.
    pub fn moving(&self, now: Timestamp) -> bool {
        self.glide
            .as_ref()
            .is_some_and(|(_, s)| s.iter().any(|s| !s.is_settled(now)))
    }
}
