//! Presence: what comes and goes. A surface or a mark is shown a
//! [`Level`], 0 gone to 1 whole, on a spring both ways: it comes on its way in and
//! goes on its way out, which is shorter, and a change of mind turns it from where
//! it is with its speed kept, never restarting or queueing. [`draw`] puts the items
//! of what is shown at a level: faded by it and grown by its [`Way`], so its ground,
//! edge, glow and content move as one.
//!
//! Pure: the time comes in as `now`; the level and the items go out.

use std::time::Duration;

use glint_core::clock::Timestamp;
use glint_core::tokens::SpringParams;

use crate::motion::{Rest, Spring};
use crate::scene::{Item, Rect};

/// How something grows as it comes and shrinks as it goes.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Way {
    /// About `point` (where the hand opened it, kept to its edge), from `from` of
    /// its size: a menu or popover out of what opened it.
    From {
        /// The point it grows from, px.
        point: (f64, f64),
        /// Its size when it starts, a share of its own, 0 to 1.
        from: f64,
    },
    /// About its own middle, from `px` inside its size on its longer side, but at
    /// most `from` of it: a mark settling onto what it marks.
    Middle {
        /// Its size when it starts, at the smallest, a share of its own.
        from: f64,
        /// How far inside its size it starts, px.
        px: f64,
    },
    /// In place: only its light comes and goes.
    Fade,
}

/// How shown one thing is: 0 gone to 1 whole, on a spring, both ways.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Level {
    spring: Spring,
    /// While it goes: when it is first all gone. A spring that would dip past 0
    /// and swing back is gone there, so what has gone never shows again.
    gone_at: Option<Timestamp>,
}

impl Level {
    /// Coming from nothing at `now` on `enter`.
    pub fn coming(now: Timestamp, enter: SpringParams) -> Self {
        let mut spring = Spring::new(enter, Rest::UNIT, 0.0);
        spring.retarget(now, 1.0);
        Self {
            spring,
            gone_at: None,
        }
    }

    /// Whole, as it was drawn: what draws its own way in leaves from here.
    pub fn whole(params: SpringParams) -> Self {
        Self {
            spring: Spring::new(params, Rest::UNIT, 1.0),
            gone_at: None,
        }
    }

    /// It is shown at `now`: from wherever it is, on `enter`, its speed kept.
    /// Nothing changes when it is already on its way in.
    pub fn show(&mut self, now: Timestamp, enter: SpringParams) {
        if !self.shown() {
            self.spring.set_params(now, enter);
            self.spring.retarget(now, 1.0);
            self.gone_at = None;
        }
    }

    /// It goes at `now`: from wherever it is, on `leave`, its speed kept.
    pub fn hide(&mut self, now: Timestamp, leave: SpringParams) {
        if self.shown() {
            self.spring.set_params(now, leave);
            self.spring.retarget(now, 0.0);
            self.gone_at = Some(first_out(&self.spring, now));
        }
    }

    /// Whether it is on its way in, or in.
    pub fn shown(&self) -> bool {
        self.gone_at.is_none()
    }

    /// How shown it is at `now`: a little past 1 as its way in settles; never
    /// below 0, and 0 once it has gone.
    pub fn value(&self, now: Timestamp) -> f64 {
        if self.gone(now) {
            0.0
        } else {
            self.spring.value(now).max(0.0)
        }
    }

    /// Whether it has gone at `now`.
    pub fn gone(&self, now: Timestamp) -> bool {
        self.gone_at.is_some_and(|at| now >= at)
    }

    /// Whether it is still moving at `now`.
    pub fn moving(&self, now: Timestamp) -> bool {
        !self.spring.is_settled(now) && !self.gone(now)
    }
}

/// When `spring`, going to 0 from `now`, first gets there: to the millisecond,
/// at or just past it (a spring's swing back takes far longer than that).
fn first_out(spring: &Spring, now: Timestamp) -> Timestamp {
    const STEP: Duration = Duration::from_millis(1);
    // Ten seconds: longer than any token's spring takes to settle.
    const MOST: u32 = 10_000;
    let mut at = now;
    for _ in 0..MOST {
        if spring.is_settled(at) || spring.value(at) <= 0.0 {
            break;
        }
        at = at + STEP;
    }
    at
}

/// The box round everything in `items`.
pub fn bounds(items: &[Item]) -> Option<Rect> {
    let mut it = items.iter().map(Item::bounds);
    let first = it.next()?;
    let (mut x0, mut y0) = (first.x, first.y);
    let (mut x1, mut y1) = (first.x + first.w, first.y + first.h);
    for r in it {
        x0 = x0.min(r.x);
        y0 = y0.min(r.y);
        x1 = x1.max(r.x + r.w);
        y1 = y1.max(r.y + r.h);
    }
    Some(Rect::new(x0, y0, x1 - x0, y1 - y0))
}

/// Draws `items` shown `level` (0 to a little past 1): faded by it and grown by
/// `way` from its start to whole. With reduced motion it only fades.
/// At 1 nothing changes.
pub fn draw(items: &mut [Item], level: f64, way: Way, reduced: bool) {
    let level = level.max(0.0);
    let alpha = level.min(1.0);
    let scale = if reduced {
        None
    } else {
        grown(items, level, way)
    };
    if alpha >= 1.0 && scale.is_none() {
        return;
    }
    for item in items.iter_mut() {
        if let Some((about, k)) = scale {
            item.scale_about(about, k);
        }
        if alpha < 1.0 {
            item.fade(alpha);
        }
    }
}

/// Where `items` grow about and how big they are at `level`; `None` when whole.
fn grown(items: &[Item], level: f64, way: Way) -> Option<((f64, f64), f64)> {
    let bounds = bounds(items)?;
    let (about, from) = match way {
        Way::Fade => return None,
        Way::From { point, from } => (
            (
                point.0.clamp(bounds.x, bounds.x + bounds.w),
                point.1.clamp(bounds.y, bounds.y + bounds.h),
            ),
            from,
        ),
        Way::Middle { from, px } => {
            let side = bounds.w.max(bounds.h).max(1.0);
            (bounds.center(), (1.0 - 2.0 * px / side).max(from))
        }
    };
    let k = from + (1.0 - from) * level;
    (k != 1.0).then_some((about, k))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scene::{Ink, Surface};
    use glint_core::tokens::{SpringName, Tokens};

    fn ms(n: u64) -> Timestamp {
        Timestamp::from_nanos(n * 1_000_000)
    }

    fn glass(rect: Rect) -> Item {
        Item::Glass {
            id: "menu",
            rect,
            radius: 8.0,
            surface: Surface::Popover,
            opacity: 1.0,
            scale: 1.0,
            brightness: 1.0,
            glint: None,
        }
    }

    #[test]
    fn it_comes_goes_faster_and_turns_back_from_where_it_is() {
        let tokens = Tokens::builtin();
        let (enter, leave) = (
            tokens.spring(SpringName::Smooth),
            tokens.spring(SpringName::Snappy),
        );
        let mut l = Level::coming(ms(0), enter);
        assert_eq!(l.value(ms(0)), 0.0);
        let mid = l.value(ms(60));
        assert!(mid > 0.0 && mid < 1.0, "{mid}");
        assert!(l.moving(ms(60)));
        // Turned back on its way: from where it is, its speed carrying a moment.
        l.hide(ms(60), leave);
        assert!((l.value(ms(60)) - mid).abs() < 1e-9);
        assert!(l.value(ms(62)) > mid - 0.05, "no jump");
        // Shown again on its way out: from where it is, no restart.
        l.show(ms(80), enter);
        let back = l.value(ms(80));
        assert!(back > 0.0, "{back}");
        assert!(!l.gone(ms(80)));
        // Whole, then gone on the shorter way out.
        assert!(!l.moving(ms(1_000)));
        assert_eq!(l.value(ms(1_000)), 1.0);
        l.hide(ms(1_000), leave);
        let tier = tokens.beats(tokens.tiers.constant.max_beats).as_millis() as u64;
        assert!(l.gone(ms(1_000 + tier)), "{}", l.value(ms(1_000 + tier)));
        assert!(!l.moving(ms(1_000 + tier)));
        assert_eq!(l.value(ms(1_000 + tier)), 0.0);
    }

    #[test]
    fn it_grows_from_its_point_settles_about_its_middle_or_only_fades() {
        let menu = Rect::new(100.0, 140.0, 200.0, 120.0);
        // From where the hand opened it, above it: its top edge stays put.
        let mut items = vec![glass(menu)];
        let way = Way::From {
            point: (150.0, 130.0),
            from: 0.9,
        };
        draw(&mut items, 0.0, way, false);
        let b = items[0].bounds();
        assert!(
            (b.w - 180.0).abs() < 1e-9 && (b.y - menu.y).abs() < 1e-9,
            "{b:?}"
        );
        assert_eq!(items[0].opacity(), 0.0);
        // About its middle, `px` inside on its longer side.
        let mut items = vec![glass(menu)];
        draw(
            &mut items,
            0.0,
            Way::Middle {
                from: 0.5,
                px: 10.0,
            },
            false,
        );
        let b = items[0].bounds();
        assert!((b.w - 180.0).abs() < 1e-9, "{b:?}");
        assert_eq!(b.center(), menu.center());
        // Fading only, and reduced motion: no growth.
        for (way, reduced) in [(Way::Fade, false), (way, true)] {
            let mut items = vec![glass(menu)];
            draw(&mut items, 0.5, way, reduced);
            assert_eq!(items[0].bounds(), menu);
            assert!((items[0].opacity() - 0.5).abs() < 1e-9);
        }
        // Whole: nothing changes.
        let mut items = vec![glass(menu)];
        draw(&mut items, 1.0, way, false);
        assert_eq!(items, vec![glass(menu)]);
        // A fill drawn on it moves with it.
        let mut items = vec![
            glass(menu),
            Item::Fill {
                id: "row",
                rect: Rect::new(110.0, 150.0, 180.0, 30.0),
                radius: 4.0,
                ink: Ink::Fill,
                opacity: 1.0,
                stroke: 0.0,
                turn: None,
            },
        ];
        draw(&mut items, 0.5, way, false);
        assert!(items[1].bounds().w < 180.0);
    }
}
