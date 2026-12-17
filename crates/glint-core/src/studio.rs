//! Studio editing, as pure functions: drag and resize with snapping, and an
//! undo history. The app maps pointer and keyboard input to these and draws the
//! result; nothing here knows about windows or time.
//!
//! Everything is in frame pixels (the output frame, not the screen), so snapping
//! behaves the same at any preview size. The caller scales its threshold to frame
//! pixels.

use crate::scene::{Placement, PxRect, wrap_degrees};

/// A line a source snapped to, in frame pixels.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Guide {
    /// A vertical line at this x.
    Vertical(f32),
    /// A horizontal line at this y.
    Horizontal(f32),
}

/// The lines sources snap to.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Targets {
    /// Vertical lines, x positions.
    pub xs: Vec<f32>,
    /// Horizontal lines, y positions.
    pub ys: Vec<f32>,
}

impl Targets {
    /// The frame's edges and center, lines `margin` px inside its edges, and the edges
    /// and centers of `others`.
    pub fn new(frame: (f32, f32), margin: f32, others: &[PxRect]) -> Self {
        let (w, h) = frame;
        let mut xs = vec![0.0, w / 2.0, w, margin, w - margin];
        let mut ys = vec![0.0, h / 2.0, h, margin, h - margin];
        for r in others {
            xs.extend([r.x, r.center().0, r.right()]);
            ys.extend([r.y, r.center().1, r.bottom()]);
        }
        Self { xs, ys }
    }
}

/// The smallest move (within `threshold`) that lines one of `points` up with one of
/// `lines`, and the line.
fn nearest(points: &[f32], lines: &[f32], threshold: f32) -> Option<(f32, f32)> {
    let mut best: Option<(f32, f32)> = None;
    for &p in points {
        for &l in lines {
            let d = l - p;
            if d.abs() <= threshold && best.is_none_or(|(b, _)| d.abs() < b.abs()) {
                best = Some((d, l));
            }
        }
    }
    best
}

/// Every line one of `points` sits on.
fn touching(points: &[f32], lines: &[f32]) -> Vec<f32> {
    let mut out: Vec<f32> = lines
        .iter()
        .copied()
        .filter(|l| points.iter().any(|p| (p - l).abs() < 0.5))
        .collect();
    out.sort_by(f32::total_cmp);
    out.dedup_by(|a, b| (*a - *b).abs() < 0.5);
    out
}

fn guides_for(rect: &PxRect, targets: &Targets) -> Vec<Guide> {
    let xs = [rect.x, rect.center().0, rect.right()];
    let ys = [rect.y, rect.center().1, rect.bottom()];
    touching(&xs, &targets.xs)
        .into_iter()
        .map(Guide::Vertical)
        .chain(
            touching(&ys, &targets.ys)
                .into_iter()
                .map(Guide::Horizontal),
        )
        .collect()
}

/// A source dragged from `start` by `(dx, dy)`: its edges or center snap to the
/// nearest target within `threshold` on each axis. Returns where it lands and the
/// guides it lines up with.
pub fn drag(
    start: PxRect,
    (dx, dy): (f32, f32),
    targets: &Targets,
    threshold: f32,
) -> (PxRect, Vec<Guide>) {
    let mut rect = PxRect::new(start.x + dx, start.y + dy, start.w, start.h);
    let xs = [rect.x, rect.center().0, rect.right()];
    if let Some((d, _)) = nearest(&xs, &targets.xs, threshold) {
        rect.x += d;
    }
    let ys = [rect.y, rect.center().1, rect.bottom()];
    if let Some((d, _)) = nearest(&ys, &targets.ys, threshold) {
        rect.y += d;
    }
    let guides = guides_for(&rect, targets);
    (rect, guides)
}

/// A corner of a source, for resizing.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Corner {
    /// Top-left.
    TopLeft,
    /// Top-right.
    TopRight,
    /// Bottom-left.
    BottomLeft,
    /// Bottom-right.
    BottomRight,
}

impl Corner {
    /// Horizontal and vertical side of the corner: -1 or 1 each.
    fn sides(self) -> (f32, f32) {
        match self {
            Corner::TopLeft => (-1.0, -1.0),
            Corner::TopRight => (1.0, -1.0),
            Corner::BottomLeft => (-1.0, 1.0),
            Corner::BottomRight => (1.0, 1.0),
        }
    }
}

/// A source resized from `start` by dragging `corner` by `(dx, dy)`. The opposite
/// corner stays put and the aspect is kept (it comes from the source and its crop).
/// The moving corner's edge snaps to the nearest target within `threshold`. The
/// height never goes below `min_h`.
pub fn resize(
    start: PxRect,
    corner: Corner,
    (dx, dy): (f32, f32),
    targets: &Targets,
    threshold: f32,
    min_h: f32,
) -> (PxRect, Vec<Guide>) {
    let aspect = start.w / start.h.max(1.0);
    let (sx, sy) = corner.sides();
    // The fixed corner.
    let fx = if sx < 0.0 { start.right() } else { start.x };
    let fy = if sy < 0.0 { start.bottom() } else { start.y };
    // The pointer's corner, before snapping; the larger relative change wins so the
    // corner follows the pointer along the diagonal.
    let grow_w = start.w + dx * sx;
    let grow_h = start.h + dy * sy;
    let mut h = if (grow_w / aspect - start.h).abs() > (grow_h - start.h).abs() {
        grow_w / aspect
    } else {
        grow_h
    };
    // Snap the moving vertical or horizontal edge, whichever is closer to a target.
    let edge_x = |h: f32| fx + sx * h * aspect;
    let edge_y = |h: f32| fy + sy * h;
    let snap_x = nearest(&[edge_x(h)], &targets.xs, threshold).map(|(d, _)| d * sx / aspect);
    let snap_y = nearest(&[edge_y(h)], &targets.ys, threshold).map(|(d, _)| d * sy);
    let dh = match (snap_x, snap_y) {
        (Some(a), Some(b)) => Some(if a.abs() <= b.abs() { a } else { b }),
        (a, b) => a.or(b),
    };
    if let Some(dh) = dh {
        h += dh;
    }
    let h = h.max(min_h);
    let w = h * aspect;
    let x = if sx < 0.0 { fx - w } else { fx };
    let y = if sy < 0.0 { fy - h } else { fy };
    let rect = PxRect::new(x, y, w, h);
    let guides = guides_for(&rect, targets);
    (rect, guides)
}

/// A bounding box resized from `start` by dragging `corner` by `(dx, dy)`:
/// the opposite corner stays put and each side follows the pointer on its own, its
/// moving edges snapping to the nearest targets within `threshold`. Neither side
/// goes below `min`.
pub fn stretch(
    start: PxRect,
    corner: Corner,
    (dx, dy): (f32, f32),
    targets: &Targets,
    threshold: f32,
    min: f32,
) -> (PxRect, Vec<Guide>) {
    let (sx, sy) = corner.sides();
    let fx = if sx < 0.0 { start.right() } else { start.x };
    let fy = if sy < 0.0 { start.bottom() } else { start.y };
    let mut edge_x = fx + sx * (start.w + dx * sx);
    let mut edge_y = fy + sy * (start.h + dy * sy);
    if let Some((d, _)) = nearest(&[edge_x], &targets.xs, threshold) {
        edge_x += d;
    }
    if let Some((d, _)) = nearest(&[edge_y], &targets.ys, threshold) {
        edge_y += d;
    }
    let w = ((edge_x - fx) * sx).max(min);
    let h = ((edge_y - fy) * sy).max(min);
    let x = if sx < 0.0 { fx - w } else { fx };
    let y = if sy < 0.0 { fy - h } else { fy };
    let rect = PxRect::new(x, y, w, h);
    let guides = guides_for(&rect, targets);
    (rect, guides)
}

/// `(x, y)` turned by `degrees` clockwise about the origin.
fn spun((x, y): (f32, f32), degrees: f32) -> (f32, f32) {
    let (s, c) = degrees.to_radians().sin_cos();
    (x * c - y * s, x * s + y * c)
}

/// A box drawn turned by `degrees` about its center, resized from `start` by
/// dragging `corner` by `(dx, dy)` on the screen. The drag is turned into
/// the box's own frame, the box resized there (`free`: each side on its own, as
/// [`stretch`]; else its shape kept, as [`resize`]), then moved so the opposite
/// corner stays where it is drawn. Nothing snaps: a turned box lines up with nothing.
pub fn resize_turned(
    start: PxRect,
    degrees: f32,
    corner: Corner,
    delta: (f32, f32),
    free: bool,
    min_h: f32,
) -> PxRect {
    let local = spun(delta, -degrees);
    let none = Targets::default();
    let (rect, _) = if free {
        stretch(start, corner, local, &none, 0.0, min_h)
    } else {
        resize(start, corner, local, &none, 0.0, min_h)
    };
    // The opposite corner is where it was in the box's own frame, but the box turns
    // about its own center, which moved: move it back by what that turn carried it.
    let (c, n) = (start.center(), rect.center());
    let d = (c.0 - n.0, c.1 - n.1);
    let turned = spun(d, degrees);
    PxRect::new(
        rect.x + d.0 - turned.0,
        rect.y + d.1 - turned.1,
        rect.w,
        rect.h,
    )
}

/// The turn, degrees clockwise, after the turn handle was taken at `from` and
/// carried to `to` (frame px), about `pivot`, from `start` degrees. With `steps`
/// (a step and how near one it must come, degrees) it holds to the nearest step
/// when near enough. Kept within a half turn either way.
pub fn turn_to(
    pivot: (f32, f32),
    from: (f32, f32),
    to: (f32, f32),
    start: f32,
    steps: Option<(f32, f32)>,
) -> f32 {
    // Degrees clockwise from 12 o'clock (y points down).
    let bearing = |p: (f32, f32)| (p.0 - pivot.0).atan2(pivot.1 - p.1).to_degrees();
    let turned = wrap_degrees(start + bearing(to) - bearing(from));
    match steps {
        Some((step, near)) if step > 0.0 => {
            let held = (turned / step).round() * step;
            if (turned - held).abs() <= near {
                wrap_degrees(held)
            } else {
                turned
            }
        }
        _ => turned,
    }
}

/// The placement for a source moved or resized to `rect`: re-anchored to the third
/// of the frame it now sits in, so it keeps its corner at any output size.
pub fn place(rect: PxRect, frame: (f32, f32)) -> Placement {
    Placement::from_rect(rect, frame, Placement::nearest_anchor(rect, frame))
}

/// Most steps kept for undo.
pub const HISTORY_CAP: usize = 200;

/// Undo and redo over whole states: Studio's are its profile's scenes and the one
/// that shows.
#[derive(Clone, Debug)]
pub struct History<T> {
    past: Vec<T>,
    future: Vec<T>,
}

impl<T> Default for History<T> {
    fn default() -> Self {
        Self {
            past: Vec::new(),
            future: Vec::new(),
        }
    }
}

impl<T: Clone + PartialEq> History<T> {
    /// An empty history.
    pub fn new() -> Self {
        Self::default()
    }

    /// Records `before`, the state as it was before a change. A new change clears
    /// redo. A change equal to the last one recorded is not recorded twice.
    pub fn record(&mut self, before: &T) {
        if self.past.last().is_some_and(|last| last == before) {
            return;
        }
        self.past.push(before.clone());
        if self.past.len() > HISTORY_CAP {
            self.past.remove(0);
        }
        self.future.clear();
    }

    /// The state to go back to, given the `current` one, if any.
    pub fn undo(&mut self, current: &T) -> Option<T> {
        let previous = self.past.pop()?;
        self.future.push(current.clone());
        Some(previous)
    }

    /// The state to go forward to, given the `current` one, if any.
    pub fn redo(&mut self, current: &T) -> Option<T> {
        let next = self.future.pop()?;
        self.past.push(current.clone());
        Some(next)
    }

    /// Whether there is anything to undo.
    pub fn can_undo(&self) -> bool {
        !self.past.is_empty()
    }

    /// Whether there is anything to redo.
    pub fn can_redo(&self) -> bool {
        !self.future.is_empty()
    }
}

#[cfg(test)]
mod turn_tests {
    use super::{Corner, Targets, resize_turned, stretch, turn_to};
    use crate::scene::PxRect;

    fn near(a: f32, b: f32) -> bool {
        (a - b).abs() < 1e-3
    }

    /// A point of `r` (its own frame) as drawn, turned by `degrees` about its center.
    fn drawn(r: PxRect, degrees: f32, p: (f32, f32)) -> (f32, f32) {
        let c = r.center();
        let (s, k) = degrees.to_radians().sin_cos();
        let (dx, dy) = (p.0 - c.0, p.1 - c.1);
        (c.0 + dx * k - dy * s, c.1 + dx * s + dy * k)
    }

    #[test]
    fn a_box_s_sides_follow_its_corner_on_their_own_and_snap() {
        let start = PxRect::new(100.0, 100.0, 200.0, 100.0);
        let none = Targets::default();
        let (r, _) = stretch(start, Corner::BottomRight, (50.0, -30.0), &none, 0.0, 10.0);
        assert_eq!(
            r,
            PxRect::new(100.0, 100.0, 250.0, 70.0),
            "its shape is free"
        );
        let (r, _) = stretch(start, Corner::TopLeft, (500.0, 0.0), &none, 0.0, 10.0);
        assert_eq!((r.w, r.right()), (10.0, 300.0), "no thinner than the least");
        let targets = Targets::new((1920.0, 1080.0), 0.0, &[]);
        let (r, _) = stretch(
            start,
            Corner::BottomRight,
            (1615.0, 0.0),
            &targets,
            8.0,
            10.0,
        );
        assert_eq!(r.right(), 1920.0, "the frame's edge holds it");
    }

    #[test]
    fn a_turned_box_resizes_in_its_own_frame_from_the_corner_drawn_opposite() {
        let start = PxRect::new(400.0, 300.0, 320.0, 180.0);
        for degrees in [0.0, 30.0, 90.0, -135.0] {
            let fixed = drawn(start, degrees, (start.x, start.y));
            // The bottom-right corner, pulled outward along the box's own diagonal.
            let out = {
                let (s, k) = degrees.to_radians().sin_cos();
                let (dx, dy) = (32.0, 18.0);
                (dx * k - dy * s, dx * s + dy * k)
            };
            for free in [false, true] {
                let r = resize_turned(start, degrees, Corner::BottomRight, out, free, 1.0);
                assert!(
                    near(r.w, 352.0) && near(r.h, 198.0),
                    "{degrees} {free}: {r:?}"
                );
                let still = drawn(r, degrees, (r.x, r.y));
                assert!(
                    near(still.0, fixed.0) && near(still.1, fixed.1),
                    "{degrees}: {still:?} was {fixed:?}"
                );
            }
        }
    }

    #[test]
    fn the_turn_handle_turns_by_the_pointer_s_bearing_and_holds_to_steps() {
        let pivot = (500.0, 500.0);
        let top = (500.0, 400.0);
        // A quarter turn clockwise: from above to the right.
        assert!(near(turn_to(pivot, top, (600.0, 500.0), 0.0, None), 90.0));
        // From an earlier turn, and past a half turn: kept within one.
        assert!(near(
            turn_to(pivot, top, (500.0, 600.0), 30.0, None),
            -150.0
        ));
        // Near a step it holds to it; farther, it is free.
        let a = turn_to(pivot, top, (600.0, 503.0), 0.0, Some((15.0, 4.0)));
        assert_eq!(a, 90.0);
        let b = turn_to(pivot, top, (600.0, 540.0), 0.0, Some((15.0, 4.0)));
        assert!(b > 111.0 && b < 112.0, "{b}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scene::{Anchor, Source};

    const FRAME: (f32, f32) = (1920.0, 1080.0);

    fn targets() -> Targets {
        Targets::new(FRAME, 32.0, &[])
    }

    #[test]
    fn a_drag_snaps_to_the_margin_and_reports_its_guides() {
        let start = PxRect::new(1000.0, 500.0, 400.0, 225.0);
        // Dropped 5 px short of the right margin line (1888) and 3 px off the bottom one.
        let (rect, guides) = drag(start, (483.0, 320.0), &targets(), 8.0);
        assert_eq!(rect.right(), 1888.0);
        assert_eq!(rect.bottom(), 1048.0);
        assert!(guides.contains(&Guide::Vertical(1888.0)));
        assert!(guides.contains(&Guide::Horizontal(1048.0)));
        // Beyond the threshold, it moves freely.
        let (free, guides) = drag(start, (100.0, 100.0), &targets(), 8.0);
        assert_eq!((free.x, free.y), (1100.0, 600.0));
        assert!(guides.is_empty());
    }

    #[test]
    fn a_drag_snaps_its_center_to_the_frame_center() {
        let start = PxRect::new(0.0, 0.0, 400.0, 200.0);
        let (rect, guides) = drag(start, (758.0, 443.0), &targets(), 8.0);
        assert_eq!(rect.center(), (960.0, 540.0));
        assert!(guides.contains(&Guide::Vertical(960.0)));
        assert!(guides.contains(&Guide::Horizontal(540.0)));
    }

    #[test]
    fn a_resize_keeps_the_aspect_and_the_opposite_corner() {
        let start = PxRect::new(1000.0, 600.0, 320.0, 180.0);
        let (rect, _) = resize(
            start,
            Corner::TopLeft,
            (-160.0, -90.0),
            &Targets::default(),
            0.0,
            10.0,
        );
        assert_eq!(rect.right(), start.right());
        assert_eq!(rect.bottom(), start.bottom());
        assert!((rect.w / rect.h - 16.0 / 9.0).abs() < 1e-4);
        assert!((rect.w - 480.0).abs() < 1e-3);
        // It never collapses.
        let (tiny, _) = resize(
            start,
            Corner::BottomRight,
            (-1000.0, -1000.0),
            &Targets::default(),
            0.0,
            20.0,
        );
        assert_eq!(tiny.h, 20.0);
        assert_eq!((tiny.x, tiny.y), (start.x, start.y));
    }

    #[test]
    fn a_resize_snaps_the_moving_edge() {
        let start = PxRect::new(1000.0, 600.0, 320.0, 180.0);
        // The right edge lands 4 px short of the margin line at 1888.
        let (rect, guides) = resize(
            start,
            Corner::BottomRight,
            (564.0, 0.0),
            &targets(),
            8.0,
            10.0,
        );
        assert!((rect.right() - 1888.0).abs() < 1e-3, "{rect:?}");
        assert!(guides.contains(&Guide::Vertical(1888.0)));
    }

    #[test]
    fn placing_a_dropped_source_re_anchors_it() {
        let rect = PxRect::new(1500.0, 800.0, 384.0, 216.0);
        let placement = place(rect, FRAME);
        assert_eq!(placement.anchor, Anchor::BottomRight);
        let back = placement.rect(FRAME, 16.0 / 9.0);
        assert!((back.x - rect.x).abs() < 1e-2 && (back.y - rect.y).abs() < 1e-2);
    }

    #[test]
    fn undo_and_redo_walk_the_history() {
        let a = vec![Source::game()];
        let b = vec![Source::game(), Source::webcam()];
        let mut c = b.clone();
        c[1].opacity = 0.5;
        let mut history = History::new();
        history.record(&a);
        history.record(&b);
        history.record(&b);
        assert_eq!(history.undo(&c), Some(b.clone()));
        assert_eq!(history.undo(&b), Some(a.clone()));
        assert!(!history.can_undo());
        assert_eq!(history.redo(&a), Some(b.clone()));
        // A new change after an undo drops what could be redone.
        history.record(&b);
        assert!(!history.can_redo());
        assert_eq!(history.redo(&b), None);
    }
}
