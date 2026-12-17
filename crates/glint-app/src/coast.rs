//! A wheel's notch glides: a page scrolled by the wheel's notches goes
//! there on `motion.touch.scroll_spring` rather than jumping a whole notch in a frame,
//! and notches turned in a row add up from where the last was going. The keys
//! bringing their focus (or a card they chose) into view glide the same way. A
//! touchpad's fine steps follow the fingers directly, as does anything else
//! that moves a page by itself (a page chosen, a search's find): that ends the glide.
//!
//! Pure: where each page is, where the wheel sends it and the time come in; where it
//! is shown goes out.

use glint_core::clock::Timestamp;

/// Less than half a pixel is no move: it would not show.
const STILL: f64 = 0.5;

/// Where a page shown at `shown`, and going to `base`, is put so a place from `y`,
/// `h` tall (laid out as shown), lies whole between `top` and `bottom`, by as little
/// as it takes; in a band too short for it, its top. Within 0 to `max`. `None` when
/// it lies there already where the page is going.
pub fn into_view(
    (y, h): (f64, f64),
    (top, bottom): (f64, f64),
    shown: f64,
    base: f64,
    max: f64,
) -> Option<f64> {
    let y = y - (base - shown);
    let to = if y < top - STILL {
        base - (top - y)
    } else if y + h > bottom + STILL {
        base + (y + h - bottom).min(y - top)
    } else {
        return None;
    };
    let to = to.clamp(0.0, max.max(0.0));
    ((to - base).abs() >= STILL).then_some(to)
}
use glint_core::tokens::Tokens;
use glint_ui::motion::{Rest, Spring};

/// A page the wheel scrolls.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Scroller {
    /// Clips' grid.
    Clips,
    /// System's page.
    System,
    /// Studio's list of sources.
    Studio,
}

/// The pages gliding, each with where it was last put.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Coasts {
    glides: Vec<Coast>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct Coast {
    scroller: Scroller,
    spring: Spring,
    /// What it was last set to: anything else found there moved it by itself.
    put: f64,
}

impl Coasts {
    /// Where the wheel's next notch adds from: where `scroller` is going, else
    /// `shown`, where it is.
    pub fn base(&self, scroller: Scroller, shown: f64) -> f64 {
        self.find(scroller)
            .filter(|c| c.put == shown)
            .map_or(shown, |c| c.spring.target())
    }

    /// The wheel sent `scroller`, shown at `shown`, to `to` at `now`: it glides
    /// there, keeping its speed if it was already going. With reduced motion it is
    /// there at once; returns what to show now.
    pub fn notch(
        &mut self,
        scroller: Scroller,
        shown: f64,
        to: f64,
        now: Timestamp,
        tokens: &Tokens,
        reduced: bool,
    ) -> f64 {
        if reduced || shown == to {
            self.stop(scroller);
            return to;
        }
        let params = tokens.spring(tokens.motion.touch.scroll_spring);
        if let Some(c) = self
            .glides
            .iter_mut()
            .find(|c| c.scroller == scroller && c.put == shown)
        {
            c.spring.retarget(now, to);
        } else {
            self.stop(scroller);
            let mut spring = Spring::new(params, Rest::PIXELS, shown);
            spring.retarget(now, to);
            self.glides.push(Coast {
                scroller,
                spring,
                put: shown,
            });
        }
        shown
    }

    /// `scroller` moved some other way: it glides no more.
    pub fn stop(&mut self, scroller: Scroller) {
        self.glides.retain(|c| c.scroller != scroller);
    }

    /// Where each gliding page is at `now`, given where each is now (`shown`): a
    /// page moved by something else since it was last put stops gliding and is not
    /// returned. A page lands where it was going as soon as it gets there: a page
    /// never goes past it and comes back.
    pub fn advance(
        &mut self,
        now: Timestamp,
        shown: impl Fn(Scroller) -> f64,
    ) -> Vec<(Scroller, f64)> {
        let mut out = Vec::new();
        self.glides.retain_mut(|c| {
            if shown(c.scroller) != c.put {
                return false;
            }
            let to = c.spring.target();
            let at = c.spring.value(now);
            let arrived = c.spring.is_settled(now) || (at - to) * (c.put - to) <= 0.0;
            let at = if arrived { to } else { at };
            c.put = at;
            out.push((c.scroller, at));
            !arrived
        });
        out
    }

    /// Whether a page is still gliding at `now`.
    pub fn moving(&self, now: Timestamp) -> bool {
        self.glides.iter().any(|c| !c.spring.is_settled(now))
    }

    fn find(&self, scroller: Scroller) -> Option<&Coast> {
        self.glides.iter().find(|c| c.scroller == scroller)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ms(n: u64) -> Timestamp {
        Timestamp::from_nanos(n * 1_000_000)
    }

    #[test]
    fn a_notch_glides_there_and_notches_in_a_row_add_up() {
        let tokens = Tokens::builtin();
        let mut c = Coasts::default();
        let mut at = 0.0;
        // A notch: nothing jumps; it is on its way.
        at = c.notch(Scroller::System, at, 100.0, ms(0), &tokens, false);
        assert_eq!(at, 0.0);
        let moved = c.advance(ms(30), |_| at);
        let (_, mid) = moved[0];
        assert!(mid > 0.0 && mid < 100.0, "{mid}");
        at = mid;
        assert!(c.moving(ms(30)));
        // Another notch adds from where it was going, not from where it is.
        assert_eq!(c.base(Scroller::System, at), 100.0);
        at = c.notch(Scroller::System, at, 200.0, ms(30), &tokens, false);
        // It lands within twice the constant tier, never past where it goes.
        let tier = tokens.beats(tokens.tiers.constant.max_beats).as_millis() as u64;
        let mut t = 30;
        while t < 30 + 2 * tier {
            t += 8;
            for (_, v) in c.advance(ms(t), |_| at) {
                assert!(v <= 200.0, "{v}");
                at = v;
            }
        }
        assert!((at - 200.0).abs() < 0.5, "{at}");
        assert!(!c.moving(ms(t + 1000)));
    }

    #[test]
    fn a_page_moved_some_other_way_stops_gliding() {
        let tokens = Tokens::builtin();
        let mut c = Coasts::default();
        c.notch(Scroller::Clips, 0.0, 300.0, ms(0), &tokens, false);
        // A page chosen sets it to 0 by itself: the glide gives it up.
        assert!(c.advance(ms(20), |_| 0.0).len() == 1);
        let put = c.advance(ms(40), |_| 0.0);
        assert!(put.is_empty(), "{put:?}");
        assert!(!c.moving(ms(40)));
        assert_eq!(c.base(Scroller::Clips, 0.0), 0.0);
    }

    #[test]
    fn with_reduced_motion_a_notch_is_there_at_once() {
        let tokens = Tokens::builtin();
        let mut c = Coasts::default();
        let at = c.notch(Scroller::Studio, 0.0, 80.0, ms(0), &tokens, true);
        assert_eq!(at, 80.0);
        assert!(!c.moving(ms(0)));
    }

    #[test]
    fn a_place_is_brought_whole_into_view_by_as_little_as_it_takes() {
        let band = (100.0, 500.0);
        // Already whole: nothing.
        assert_eq!(into_view((200.0, 50.0), band, 0.0, 0.0, 1_000.0), None);
        // Under the foot: up just enough; over the head: down just enough.
        assert_eq!(
            into_view((480.0, 50.0), band, 0.0, 0.0, 1_000.0),
            Some(30.0)
        );
        assert_eq!(
            into_view((60.0, 50.0), band, 300.0, 300.0, 1_000.0),
            Some(260.0)
        );
        // Taller than the band: its top shows.
        assert_eq!(
            into_view((300.0, 600.0), band, 0.0, 0.0, 1_000.0),
            Some(200.0)
        );
        // Within the page's reach.
        assert_eq!(into_view((480.0, 50.0), band, 0.0, 0.0, 10.0), Some(10.0));
        // Laid out at 0 while the page is going to 40: from where it goes.
        assert_eq!(into_view((480.0, 50.0), band, 0.0, 40.0, 1_000.0), None);
        assert_eq!(
            into_view((560.0, 50.0), band, 0.0, 40.0, 1_000.0),
            Some(110.0)
        );
    }
}
