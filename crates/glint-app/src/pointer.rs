//! The pointer's shape says what a press will do: an I-beam over what
//! is typed into, Windows' resize arrows on the selection's corners, the move cross
//! on the selected source, an open hand on its turn handle, closed while it turns.
//! Everywhere else the plain arrow, as Windows' own apps keep it on buttons.
//!
//! Pure: the app and its layout come in; the shape goes out, and the shell sets it.

use glint_core::studio::Corner;
use glint_core::tokens::Tokens;

use crate::app::{App, Tab};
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
}

/// The pointer's shape over what is under it now.
pub fn shape(app: &App, layout: &Layout, tokens: &Tokens) -> Shape {
    if let Some(grab) = app.studio.grabbed() {
        return of_grab(grab, true);
    }
    // A trim held keeps its arrows wherever the hand goes.
    if matches!(app.pressed, Some(Target::Trim(_))) {
        return Shape::ResizeEw;
    }
    match app.hover {
        Target::Trim(_) => Shape::ResizeEw,
        // The crop moves where it is taken.
        Target::Crop => Shape::Move,
        Target::Title | Target::SceneName | Target::Words => Shape::Text,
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
