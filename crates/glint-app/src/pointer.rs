//! The pointer's shape says what a press will do: an I-beam over what
//! is typed into, Windows' resize arrows on the selection's corners, the move cross
//! on the selected source, an open hand on its turn handle, closed while it turns.
//! Everywhere else the plain arrow, as Windows' own apps keep it on buttons.
//!
//! Where it moves is held for the next frame: a mouse can report thousands of
//! times a second, and the app hears its last place once a frame, and before
//! anything else, so a press lands where the pointer is.
//!
//! Pure: the app and its layout come in; the shape goes out, and the shell sets it.

use std::time::Duration;

use glint_core::studio::Corner;
use glint_core::tokens::Tokens;

use crate::app::{App, Msg, Tab};
use crate::clips::Field;
use crate::studio::Grab;
use crate::view::{Layout, Target};

/// A pointer shape, by what it means rather than how it looks.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Shape {
    /// The arrow.
    #[default]
    Arrow,
    /// Text is typed here.
    Text,
    /// A press takes the selection to move it.
    Move,
    /// A press takes the turn handle.
    Grab,
    /// The turn handle is held.
    Grabbing,
    /// A corner resizes along top-left to bottom-right.
    ResizeNwse,
    /// A corner resizes along top-right to bottom-left.
    ResizeNesw,
    /// An edge moves along the timeline: a piece's trim handle.
    ResizeEw,
    /// None: over a clip full screen once its controls have gone.
    Hidden,
}

/// The pointer's shape over what is under it now.
pub fn shape(app: &App, layout: &Layout, tokens: &Tokens) -> Shape {
    if app.bare() && !app.controls.on() {
        return Shape::Hidden;
    }
    if let Some(grab) = app.studio.grabbed() {
        return of_grab(grab, true);
    }
    // A trim held keeps its arrows wherever the hand goes.
    if matches!(app.pressed, Some(Target::Trim(_))) {
        return Shape::ResizeEw;
    }
    // The search's capsule, open: what is typed goes there.
    let (x, y) = app.pointer;
    let at = glint_ui::scene::Rect::new(x, y, 0.0, 0.0);
    let search = layout.palette.as_ref().filter(|_| app.palette.open);
    if search.is_some_and(|l| l.capsule.holds(&at, 0.0)) {
        return Shape::Text;
    }
    match app.hover {
        Target::Trim(_) => Shape::ResizeEw,
        // The crop moves where it is taken.
        Target::Crop => Shape::Move,
        Target::Title
        | Target::TagDraft
        | Target::ShapeDraft
        | Target::SceneName
        | Target::Words => Shape::Text,
        // The library's search, grown out of the Island.
        Target::Search if app.clips.field == Some(Field::Search) => Shape::Text,
        Target::Field(field) if field.typed() => Shape::Text,
        Target::Canvas if app.tab == Tab::Studio && app.popover.is_none() => {
            let p = layout.to_frame(app.pointer.0, app.pointer.1);
            match app.studio.hit(p, App::reach(layout, tokens)) {
                // Only the selection moves under the cross: a press elsewhere
                // chooses first.
                Some((i, grab))
                    if !app.studio.locked(i)
                        && (grab != Grab::Move || app.studio.selected == Some(i)) =>
                {
                    of_grab(grab, false)
                }
                _ => Shape::Arrow,
            }
        }
        _ => Shape::Arrow,
    }
}

fn of_grab(grab: Grab, held: bool) -> Shape {
    match grab {
        Grab::Move => Shape::Move,
        Grab::Turn if held => Shape::Grabbing,
        Grab::Turn => Shape::Grab,
        Grab::Resize(Corner::TopLeft | Corner::BottomRight) => Shape::ResizeNwse,
        Grab::Resize(Corner::TopRight | Corner::BottomLeft) => Shape::ResizeNesw,
    }
}

/// The pointer's last place since the app last heard it, in the window's logical
/// pixels.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Moves(Option<(f64, f64)>);

impl Moves {
    /// The pointer moved to `(x, y)`.
    pub fn moved(&mut self, x: f64, y: f64) {
        self.0 = Some((x, y));
    }

    /// The move to hand the app, once, if the pointer moved since it last heard.
    pub fn take(&mut self) -> Option<Msg> {
        self.0.take().map(|(x, y)| Msg::Pointer(x, y))
    }

    /// What the app hears for `msg`: the move held first, so a press, a wheel or
    /// a key lands where the pointer is.
    pub fn then(&mut self, msg: Msg) -> Vec<Msg> {
        self.take().into_iter().chain([msg]).collect()
    }
}

/// How long a frame for the pointer's move waits, `since` the frame before began:
/// `None` when it is due and drawn in the move's own handling. Windows hands out a
/// paint only when no input waits, and while a fast mouse moves some always does,
/// so a frame merely asked for could wait many refreshes.
pub fn frame_wait(since: Option<Duration>, interval: Duration) -> Option<Duration> {
    since
        .and_then(|since| interval.checked_sub(since))
        .filter(|left| !left.is_zero())
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::{Moves, frame_wait};
    use crate::app::Msg;

    /// A second of an 8,000 Hz mouse between two frames: the app hears one move,
    /// the last, and nothing more until the pointer moves again.
    #[test]
    fn moves_between_frames_are_heard_once_at_the_last_place() {
        let mut moves = Moves::default();
        for i in 0..8_000_u32 {
            moves.moved(f64::from(i), 10.0);
        }
        assert_eq!(moves.take(), Some(Msg::Pointer(7_999.0, 10.0)));
        assert_eq!(moves.take(), None);
    }

    /// A second of an 8,000 Hz mouse that never lets the queue run dry: the moves
    /// alone draw a frame at every refresh, and none between.
    #[test]
    fn moves_alone_keep_the_frames_coming_at_the_display_s_pace() {
        let interval = Duration::from_micros(2_778);
        let step = Duration::from_micros(125);
        let (mut since, mut frames, mut longest) = (None, 0, Duration::ZERO);
        for _ in 0..8_000 {
            if frame_wait(since, interval).is_none() {
                longest = longest.max(since.unwrap_or_default());
                since = Some(Duration::ZERO);
                frames += 1;
            }
            since = since.map(|s: Duration| s + step);
        }
        assert!((340..=360).contains(&frames), "{frames}");
        assert!(longest < interval + step, "{longest:?}");
    }

    /// A press after moves comes after the last of them, and alone without any.
    #[test]
    fn a_press_lands_where_the_pointer_last_moved() {
        let mut moves = Moves::default();
        moves.moved(3.0, 4.0);
        moves.moved(5.0, 6.0);
        assert_eq!(moves.then(Msg::Press), [Msg::Pointer(5.0, 6.0), Msg::Press]);
        assert_eq!(moves.then(Msg::Release), [Msg::Release]);
    }
}
