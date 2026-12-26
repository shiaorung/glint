//! Where the window goes: its first size and place on the display it opens on, where
//! it was left the last time, and back within reach when the display it was on is
//! gone.
//!
//! Pure: the displays come in, each a work area (less its taskbar) in the desktop's own
//! pixels and its scale; a place goes out, and the shell moves the window.

use glint_ui::scene::Rect;
use serde::{Deserialize, Serialize};

/// Where the window goes.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Place {
    /// Its top left, in the desktop's own pixels.
    pub at: [f64; 2],
    /// Its size, logical px: a window takes on the scale of the display it comes to on
    /// its way there, and its pixels with it.
    pub size: [f64; 2],
}

/// Where the window was as Glint closed, neither maximized nor full screen.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Left {
    /// Its top left, in the desktop's own pixels.
    pub at: [f64; 2],
    /// Its size, logical px: the same on a display of another scale.
    pub size: [f64; 2],
    /// It was maximized over that.
    pub maximized: bool,
}

/// How the window stands, as Windows has it.
#[derive(Clone, Copy, Debug)]
pub struct Stands {
    /// All of it, in the desktop's own pixels.
    pub window: Rect,
    /// Its display's scale.
    pub scale: f64,
    /// It is maximized.
    pub maximized: bool,
}

impl Left {
    /// The window stands as `now`, after `kept`. Maximized, it goes back to the place
    /// kept, or to the display it fills where most of that is on another one.
    pub fn noted(kept: Option<Self>, now: &Stands) -> Option<Self> {
        let Rect { x, y, w, h } = now.window;
        if !now.maximized {
            return Some(Self {
                at: [x, y],
                size: [w / now.scale, h / now.scale],
                maximized: false,
            });
        }
        let mut left = kept?;
        left.maximized = true;
        let [w, h] = left.size.map(|side| side * now.scale);
        let under = Rect::new(left.at[0], left.at[1], w, h);
        if shared(&now.window, &under) * 2.0 < w * h {
            left.at = [x, y];
        }
        Some(left)
    }
}

/// The window where it was `left`, on the display most of it was on: `None` where none shows
/// enough of its strip, `strip` logical px tall, to take hold of it, and it opens as the
/// first time. All of it is on that display, no larger than there is room for now, nor
/// smaller than `least`.
pub fn again(left: &Left, displays: &[(Rect, f64)], strip: f64, least: [f64; 2]) -> Option<Place> {
    let known = left.at.iter().chain(&left.size).all(|v| v.is_finite());
    let [x, y] = left.at;
    let on = |(area, scale): &(Rect, f64)| {
        let [w, h] = left.size.map(|side| side * scale);
        let window = Rect::new(x, y, w, h);
        held(window, strip * scale, area).then(|| shared(area, &window))
    };
    let (_, (area, scale)) = displays
        .iter()
        .filter(|_| known)
        .filter_map(|display| Some((on(display)?, display)))
        .max_by(|(a, _), (b, _)| a.total_cmp(b))?;
    let side = |i: usize, room: f64| (left.size[i] * scale).min(room).max(least[i] * scale);
    let (w, h) = (side(0, area.w), side(1, area.h));
    Some(placed(*area, *scale, (x, y), (w, h)))
}

/// How much of `a` and `b` lies in both, px².
fn shared(a: &Rect, b: &Rect) -> f64 {
    let across = (a.x + a.w).min(b.x + b.w) - a.x.max(b.x);
    let down = (a.y + a.h).min(b.y + b.h) - a.y.max(b.y);
    across.max(0.0) * down.max(0.0)
}

/// The window as it first opens on a display whose work area is `work` and whose
/// scale is `scale`: `open` logical px, or as much of it as leaves `gutter` free on
/// every side, never under `least` (what the layout needs), in the middle.
pub fn first(work: Rect, scale: f64, open: [f64; 2], least: [f64; 2], gutter: f64) -> Place {
    let side = |i: usize, room: f64| {
        let free = room - 2.0 * gutter * scale;
        (open[i] * scale).min(free).max(least[i] * scale)
    };
    middle(work, scale, (side(0, work.w), side(1, work.h)))
}

/// Where the window goes when no display shows it as it `stands`: `None` while one
/// does. It is held by the strip along its top, `strip` logical px tall, so a piece of
/// that as wide has to lie on one of `displays` (the main one first). Brought back, it is
/// in the middle of the main display, no larger than that has room for.
pub fn back_in_reach(stands: &Stands, strip: f64, displays: &[(Rect, f64)]) -> Option<Place> {
    let (main, scale) = displays.first()?;
    let grip = strip * stands.scale;
    let lost = !displays
        .iter()
        .any(|(area, _)| held(stands.window, grip, area));
    let side = |now: f64, room: f64| (now / stands.scale * scale).min(room);
    let size = (side(stands.window.w, main.w), side(stands.window.h, main.h));
    lost.then(|| middle(*main, *scale, size))
}

/// Whether enough of `window`'s strip lies in `area` to take hold of.
fn held(window: Rect, strip: f64, area: &Rect) -> bool {
    let across = (window.x + window.w).min(area.x + area.w) - window.x.max(area.x);
    let down = (window.y + strip).min(area.y + area.h) - window.y.max(area.y);
    across >= strip && down >= strip / 2.0
}

/// `size` in the middle of `work`.
fn middle(work: Rect, scale: f64, size: (f64, f64)) -> Place {
    let at = (
        work.x + (work.w - size.0) / 2.0,
        work.y + (work.h - size.1) / 2.0,
    );
    placed(work, scale, at, size)
}

/// `size` at `at`, or as near to it as is all in `work`. Larger than that, its top right
/// shows, where the window's own buttons are.
fn placed(work: Rect, scale: f64, at: (f64, f64), size: (f64, f64)) -> Place {
    let (right, foot) = (work.x + work.w - size.0, work.y + work.h - size.1);
    Place {
        at: [
            at.0.max(work.x).min(right).round(),
            at.1.min(foot).max(work.y).round(),
        ],
        size: [size.0 / scale, size.1 / scale],
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const OPEN: [f64; 2] = [1344.0, 840.0];
    const LEAST: [f64; 2] = [960.0, 600.0];
    const GUTTER: f64 = 24.0;

    /// The window as it stands there, on a display of `scale`.
    fn on(place: Place, scale: f64) -> Rect {
        let ([x, y], [w, h]) = (place.at, place.size);
        Rect::new(x, y, w * scale, h * scale)
    }

    fn opened(work: (f64, f64), scale: f64) -> Rect {
        let work = Rect::new(0.0, 0.0, work.0, work.1);
        let r = on(first(work, scale, OPEN, LEAST, GUTTER), scale);
        let (cx, _) = work.center();
        if r.w <= work.w {
            assert!((r.center().0 - cx).abs() <= 1.0, "in the middle: {r:?}");
        }
        r
    }

    /// On common displays, less a 48 px taskbar: the whole window is on screen, as
    /// large as it opens where there is room for it.
    #[test]
    fn the_first_window_fits_the_display_it_opens_on() {
        for (work, scale) in [
            ((1920.0, 1032.0), 1.0),
            ((1920.0, 1020.0), 1.25),
            ((1920.0, 1008.0), 1.5),
            ((2560.0, 1392.0), 1.0),
            ((2560.0, 1504.0), 2.0),
            ((3840.0, 2088.0), 1.5),
            ((1366.0, 720.0), 1.0),
        ] {
            let r = opened(work, scale);
            let area = Rect::new(0.0, 0.0, work.0, work.1);
            assert!(area.holds(&r, 0.0), "{work:?} at {scale}: {r:?}");
            assert!(r.w >= LEAST[0] * scale && r.h >= LEAST[1] * scale);
            let room = |a: f64| a - 2.0 * GUTTER * scale;
            let want =
                |open: f64, least: f64, a: f64| (open * scale).min(room(a)).max(least * scale);
            assert!((r.w - want(OPEN[0], LEAST[0], work.0)).abs() < 1.0);
            assert!((r.h - want(OPEN[1], LEAST[1], work.1)).abs() < 1.0);
        }
    }

    /// On a display smaller than the least the layout needs, the window keeps that
    /// size and shows its top right, where it is closed from.
    #[test]
    fn a_window_too_large_for_the_display_shows_its_buttons() {
        let r = opened((1366.0, 696.0), 1.5);
        assert_eq!((r.w, r.h), (1440.0, 900.0));
        assert_eq!((r.x + r.w, r.y), (1366.0, 0.0));
        // Beside another display, and under a taskbar at the top.
        let work = Rect::new(-1366.0, 48.0, 1366.0, 696.0);
        let r = on(first(work, 1.5, OPEN, LEAST, GUTTER), 1.5);
        assert_eq!((r.x + r.w, r.y), (0.0, 48.0));
    }

    /// The window opens where and as large as it was left, on a display of any
    /// scale, and as the first time where its display is gone.
    #[test]
    fn the_window_opens_where_it_was_left() {
        let main = (Rect::new(0.0, 0.0, 2560.0, 1392.0), 1.0);
        let side = (Rect::new(-1920.0, 0.0, 1920.0, 1032.0), 1.25);
        let left = Left {
            at: [-1800.0, 60.0],
            size: [1200.0, 700.0],
            maximized: false,
        };
        let again = |left: &Left, displays: &[(Rect, f64)]| again(left, displays, 44.0, LEAST);
        let there = again(&left, &[main, side]).expect("there");
        assert_eq!((there.at, there.size), (left.at, left.size));
        // Launch after launch: closed there, it is left as it was.
        let stands = Stands {
            window: on(there, 1.25),
            scale: 1.25,
            maximized: false,
        };
        assert_eq!(Left::noted(None, &stands), Some(left));
        assert_eq!(again(&left, &[main]), None, "unplugged");
        let damaged = Left {
            at: [f64::NAN, 0.0],
            ..left
        };
        assert_eq!(again(&damaged, &[main, side]), None);
        let tiny = Left {
            size: [1.0; 2],
            at: [-300.0, 100.0],
            ..left
        };
        assert_eq!(again(&tiny, &[side]), None, "too small to take hold of");
    }

    /// On a display with less room than when it was left, or left hanging off one, all
    /// of the window is there: its buttons, and what is at its foot.
    #[test]
    fn all_of_the_window_opens_on_its_display() {
        let left = Left {
            at: [608.0, 276.0],
            size: [1344.0, 840.0],
            maximized: false,
        };
        for (w, h, scale, at) in [
            (2560.0, 1392.0, 1.0, [608.0, 276.0]),
            (1920.0, 1032.0, 1.0, [576.0, 192.0]),
            (1920.0, 1032.0, 1.5, [0.0, 0.0]),
        ] {
            let area = Rect::new(0.0, 0.0, w, h);
            let there = again(&left, &[(area, scale)], 44.0, LEAST).expect("there");
            assert!(area.holds(&on(there, scale), 0.001), "{there:?}");
            assert_eq!(there.at, at);
        }
        // Over two displays, it is the one with most of it, whichever is listed first.
        let across = Left {
            at: [2500.0, 100.0],
            ..left
        };
        let mut two = [0.0, 2560.0].map(|x| (Rect::new(x, 0.0, 2560.0, 1392.0), 1.0));
        for _ in 0..2 {
            let there = again(&across, &two, 44.0, LEAST).expect("there");
            assert_eq!(there.at, [2560.0, 100.0]);
            two.reverse();
        }
        let hung = Left {
            at: [-1000.0, 900.0],
            ..left
        };
        let area = Rect::new(0.0, 0.0, 2560.0, 1392.0);
        let there = again(&hung, &[(area, 1.0)], 44.0, LEAST).expect("there");
        assert_eq!(there.at, [0.0, 552.0]);
    }

    /// Maximized, the place under the window is kept, whoever maximized it; on another
    /// display, it opens on that one.
    #[test]
    fn a_maximized_window_goes_back_to_the_place_under_it() {
        let stands = |x: f64, w: f64, maximized: bool| Stands {
            window: Rect::new(x, 0.0, w, 1392.0),
            scale: 1.0,
            maximized,
        };
        let under = Left::noted(None, &stands(300.0, 1344.0, false)).expect("noted");
        let filled = Left::noted(Some(under), &stands(0.0, 2560.0, true)).expect("noted");
        assert_eq!((filled.at, filled.size), (under.at, under.size));
        assert!(filled.maximized);
        let moved = Left::noted(Some(filled), &stands(2560.0, 2560.0, true)).expect("noted");
        assert_eq!((moved.at, moved.size), ([2560.0, 0.0], under.size));
        // Only its edge on the display it fills: that is not where it was.
        let edge = Left::noted(None, &stands(2500.0, 1344.0, false)).expect("noted");
        let other = Left::noted(Some(edge), &stands(0.0, 2560.0, true)).expect("noted");
        assert_eq!(other.at, [0.0, 0.0]);
        let same = Left::noted(Some(edge), &stands(2560.0, 2560.0, true)).expect("noted");
        assert_eq!(same.at, edge.at);
        let restored = Left::noted(Some(moved), &stands(300.0, 1344.0, false));
        assert_eq!(restored, Some(under));
        assert_eq!(Left::noted(None, &stands(0.0, 2560.0, true)), None);
    }

    /// A window whose display is gone comes to the main one, whole; one any display
    /// shows by its strip is left where it was put.
    #[test]
    fn a_window_on_a_display_that_is_gone_comes_back() {
        let main = (Rect::new(0.0, 0.0, 1920.0, 1032.0), 1.0);
        let right = (Rect::new(1920.0, 0.0, 2560.0, 1392.0), 1.0);
        let stands = |x: f64, y: f64, w: f64, h: f64| Stands {
            window: Rect::new(x, y, w, h),
            scale: 1.0,
            maximized: false,
        };
        let window = stands(2200.0, 100.0, 2000.0, 1200.0);
        assert_eq!(back_in_reach(&window, 44.0, &[main, right]), None);
        let back = back_in_reach(&window, 44.0, &[main]).expect("moved");
        assert_eq!((back.at, back.size), ([0.0, 0.0], [1920.0, 1032.0]));
        // Small enough, it keeps its size, as large on a display of another scale.
        let small = stands(2200.0, 100.0, 960.0, 600.0);
        let back = back_in_reach(&small, 44.0, &[main]).expect("moved");
        assert_eq!((back.at, back.size), ([480.0, 216.0], [960.0, 600.0]));
        let laptop = (Rect::new(0.0, 0.0, 1920.0, 1008.0), 1.5);
        let back = back_in_reach(&small, 44.0, &[laptop]).expect("moved");
        assert_eq!((back.at, back.size), ([240.0, 54.0], [960.0, 600.0]));
        // Hung off a side by hand, with a hold on its strip still showing.
        let hung = stands(1860.0, 900.0, 960.0, 600.0);
        assert_eq!(back_in_reach(&hung, 44.0, &[main]), None);
        // Its strip above the display or under the taskbar: no hold.
        for y in [-600.0, 1040.0] {
            let lost = stands(200.0, y, 960.0, 600.0);
            assert!(back_in_reach(&lost, 44.0, &[main]).is_some(), "{y}");
        }
        // No display known: nowhere better to go.
        assert_eq!(back_in_reach(&window, 44.0, &[]), None);
    }
}
