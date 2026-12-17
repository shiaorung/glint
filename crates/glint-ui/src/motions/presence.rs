//! What leaves animates, filmed with the code the app
//! draws it with ([`crate::motion::presence`]):
//!
//! - `presence-popover`: a menu grows out of its field, is put away (it shrinks
//!   back toward the field and fades, faster than it came), is opened again on its
//!   way out (it turns back from where it is, no restart) and is put away for good.
//!   Opening is a press: the select cue, at the press. Reduced: it only fades.
//! - `presence-mark`: Studio's selection settles onto its source as hover lights,
//!   lets go of it, is taken again on its way out and let go for good. A selection:
//!   constant tier, silent.
//! - `presence-readout`: the editor's playhead scrubbed: its time comes onto the
//!   ruler with the snap guide under it, goes when let go, is taken again on its
//!   way out and let go for good. It only fades, so reduced motion is
//!   the same. Constant tier, silent: the drag itself is the feedback.

use std::time::Duration;

use glint_core::tokens::{SpringName, Tokens};

use super::{CueMark, NamedMotion, TierName, at, cue_impact};
use crate::motion::presence::{Level, Way, draw};
use crate::scene::{Ink, Item, Rect, Scene, Surface};

const STAGE: (f64, f64) = (360.0, 280.0);
/// Filmed over two beats: in, out, back on its way out, and out for good.
const LENGTH_BEATS: f64 = 2.0;
/// When it is put away, opened again, and put away for good, in beats: the second
/// comes a twelfth of a beat into its way out.
const SCRIPT: [(f64, bool); 3] = [(0.6, false), (0.6 + 1.0 / 12.0, true), (1.4, false)];

/// What is filmed coming and going.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Kind {
    /// A menu out of its field.
    Popover,
    /// Studio's selection on its source.
    Mark,
    /// A drag's time on the editor's ruler.
    Readout,
}

/// Something that comes and goes, both ways.
pub struct Presence {
    kind: Kind,
    reduced: bool,
}

impl Presence {
    /// A menu out of its field, with motion.
    pub fn popover() -> Self {
        Self {
            kind: Kind::Popover,
            reduced: false,
        }
    }

    /// A menu out of its field, with reduced motion: it only fades.
    pub fn popover_reduced() -> Self {
        Self {
            kind: Kind::Popover,
            reduced: true,
        }
    }

    /// Studio's selection on its source.
    pub fn mark() -> Self {
        Self {
            kind: Kind::Mark,
            reduced: false,
        }
    }

    /// A drag's time on the editor's ruler.
    pub fn readout() -> Self {
        Self {
            kind: Kind::Readout,
            reduced: false,
        }
    }
}

/// How shown it is `t` in, opened at 0 on `enter`, the script played on `leave`
/// and `enter`.
fn level(tokens: &Tokens, t: Duration, enter: SpringName, leave: SpringName) -> f64 {
    let (enter, leave) = (tokens.spring(enter), tokens.spring(leave));
    let mut level = Level::coming(at(Duration::ZERO), enter);
    for (beats, open) in SCRIPT {
        let when = tokens.beats(beats);
        if when > t {
            break;
        }
        if open {
            level.show(at(when), enter);
        } else {
            level.hide(at(when), leave);
        }
    }
    level.value(at(t))
}

/// The field, and the menu under it.
fn places(tokens: &Tokens) -> (Rect, Rect) {
    let (s, row) = (&tokens.space, tokens.layout.row);
    let field = Rect::new(s.xl, s.xl, STAGE.0 - 2.0 * s.xl, row);
    let menu = Rect::new(
        field.x,
        field.y + field.h + s.xs,
        field.w,
        4.0 * row + 2.0 * s.xs,
    );
    (field, menu)
}

/// A glass surface at `rect`.
fn glass(id: &'static str, rect: Rect, radius: f64) -> Item {
    Item::Glass {
        id,
        rect,
        radius,
        surface: Surface::Popover,
        opacity: 1.0,
        scale: 1.0,
        brightness: 1.0,
        glint: None,
    }
}

/// A fill at `rect`: `stroke` 0 fills it.
fn fill(id: &'static str, rect: Rect, radius: f64, ink: Ink, stroke: f64) -> Item {
    Item::Fill {
        id,
        rect,
        radius,
        ink,
        opacity: 1.0,
        stroke,
        turn: None,
    }
}

impl NamedMotion for Presence {
    fn name(&self) -> &'static str {
        match (self.kind, self.reduced) {
            (Kind::Popover, false) => "presence-popover",
            (Kind::Popover, true) => "presence-popover-reduced",
            (Kind::Mark, _) => "presence-mark",
            (Kind::Readout, _) => "presence-readout",
        }
    }

    fn tier(&self) -> TierName {
        match self.kind {
            Kind::Popover => TierName::Common,
            Kind::Mark | Kind::Readout => TierName::Constant,
        }
    }

    fn stage(&self) -> (f64, f64) {
        STAGE
    }

    fn length(&self, tokens: &Tokens) -> Duration {
        tokens.beats(LENGTH_BEATS)
    }

    fn cues(&self, tokens: &Tokens) -> Vec<CueMark> {
        match self.kind {
            // Opening is a press: the select cue, at the press.
            Kind::Popover => vec![CueMark {
                cue: "select",
                start: Duration::ZERO,
                keyframe: cue_impact(tokens, "select"),
            }],
            // A selection is silent, and so is a drag's readout.
            Kind::Mark | Kind::Readout => Vec::new(),
        }
    }

    fn scene(&self, tokens: &Tokens, t: Duration) -> Scene {
        match self.kind {
            Kind::Popover => popover(tokens, t, self.reduced),
            Kind::Mark => mark(tokens, t),
            Kind::Readout => readout(tokens, t),
        }
    }

    fn reduced(&self) -> bool {
        self.reduced
    }
}

/// The field, and its menu coming and going.
fn popover(tokens: &Tokens, t: Duration, reduced: bool) -> Scene {
    let (field, menu) = places(tokens);
    let (s, row) = (&tokens.space, tokens.layout.row);
    let radius = tokens.shape.radius_md;
    let mut items = vec![glass("field", field, radius)];
    let m = &tokens.motion;
    let k = level(tokens, t, m.touch.open_spring, m.presence.leave_spring);
    if k > 0.0 {
        let start = items.len();
        items.push(glass("menu", menu, radius));
        for i in 0..4 {
            let r = Rect::new(
                menu.x + s.xs,
                menu.y + s.xs + f64::from(i) * row,
                menu.w - 2.0 * s.xs,
                row,
            );
            let ink = if i == 0 { Ink::Accent } else { Ink::Fill };
            items.push(fill("menu row", r, tokens.shape.radius_sm, ink, 0.0));
        }
        // It grows from the field's foot, where the hand opened it.
        let way = Way::From {
            point: (field.x + field.w / 2.0, field.y + field.h),
            from: m.touch.open_from,
        };
        draw(&mut items[start..], k, way, reduced);
    }
    Scene::new(STAGE.0, STAGE.1, items)
}

/// The source, and the selection settling on it and letting go.
fn mark(tokens: &Tokens, t: Duration) -> Scene {
    let (s, l) = (&tokens.space, &tokens.layout);
    let source = Rect::new(
        s.xl * 2.0,
        s.xl * 3.0,
        STAGE.0 - 4.0 * s.xl,
        STAGE.1 - 5.0 * s.xl,
    );
    let mut items = vec![fill("source", source, 0.0, Ink::Background, 0.0)];
    let m = &tokens.motion;
    let k = level(tokens, t, m.presence.mark_spring, m.presence.leave_spring);
    if k > 0.0 {
        let start = items.len();
        items.push(fill("selection", source, 0.0, Ink::Accent, l.focus));
        let reach = tokens.studio.turn_reach;
        let top = (source.x + source.w / 2.0, source.y - reach);
        let stem = Rect::new(top.0 - l.hairline / 2.0, top.1, l.hairline, reach);
        items.push(fill("turn stem", stem, 0.0, Ink::Accent, 0.0));
        let knob = Rect::centered(top.0, top.1, l.handle, l.handle);
        items.push(fill("turn handle", knob, l.handle / 2.0, Ink::Accent, 0.0));
        for (cx, cy) in [
            (source.x, source.y),
            (source.x + source.w, source.y),
            (source.x, source.y + source.h),
            (source.x + source.w, source.y + source.h),
        ] {
            let r = Rect::centered(cx, cy, l.handle, l.handle);
            let round = tokens.shape.radius_xs * 0.5;
            items.push(fill("handle", r, round, Ink::Accent, 0.0));
        }
        let way = Way::Middle {
            from: m.touch.open_from,
            px: m.presence.mark_px,
        };
        draw(&mut items[start..], k, way, false);
    }
    Scene::new(STAGE.0, STAGE.1, items)
}

/// The ruler over the lanes and the playhead on it, and the drag's readout and
/// its snap guide coming and going, as the editor draws them.
fn readout(tokens: &Tokens, t: Duration) -> Scene {
    let (s, l) = (&tokens.space, &tokens.layout);
    let ruler = Rect::new(s.xl, s.xl * 3.0, STAGE.0 - 2.0 * s.xl, l.ruler);
    let lanes = Rect::new(
        ruler.x,
        ruler.y + ruler.h,
        ruler.w,
        STAGE.1 - ruler.y - ruler.h - s.xl * 2.0,
    );
    let x = ruler.x + ruler.w * 0.4;
    let line = Rect::new(
        x - l.focus / 2.0,
        ruler.y,
        l.focus,
        lanes.y + lanes.h - ruler.y,
    );
    let head = Rect::centered(x, ruler.y + ruler.h / 2.0, s.md, ruler.h);
    let mut items = vec![
        fill("lanes", lanes, tokens.shape.radius_xs, Ink::Well, 0.0),
        fill("playhead", line, 0.0, Ink::Accent, 0.0),
        fill("playhead head", head, s.xs, Ink::Accent, 0.0),
    ];
    let m = &tokens.motion;
    let k = level(tokens, t, m.presence.mark_spring, m.presence.leave_spring);
    if k > 0.0 {
        let start = items.len();
        let guide = Rect::new(x, ruler.y + ruler.h, l.hairline, lanes.h);
        items.push(fill("snap guide", guide, 0.0, Ink::Accent, 0.0));
        // As wide as "0:12.50" and its margins, the time itself left out, beside
        // the head as the editor stands it.
        let w = 4.0 * s.lg;
        let left = glint_core::ruler::beside(x, w, (s.md, s.xs), (ruler.x, ruler.x + ruler.w));
        let pill = Rect::new(left, ruler.y, w, ruler.h);
        items.push(fill("readout", pill, ruler.h / 2.0, Ink::Accent, 0.0));
        draw(&mut items[start..], k, Way::Fade, false);
    }
    Scene::new(STAGE.0, STAGE.1, items)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The menu's glass at `t`, if drawn.
    fn menu(motion: &dyn NamedMotion, tokens: &Tokens, t: Duration) -> Option<Item> {
        motion
            .scene(tokens, t)
            .items
            .into_iter()
            .find(|i| i.id() == "menu")
    }

    #[test]
    fn it_comes_goes_faster_turns_back_mid_way_and_is_gone() {
        let tokens = Tokens::builtin();
        let motion = Presence::popover();
        let ms = Duration::from_millis;
        let whole = menu(&motion, &tokens, tokens.beats(0.5)).expect("open");
        assert!((whole.opacity() - 1.0).abs() < 1e-3);
        // A twelfth of a beat into its way out it has partly gone...
        let close = tokens.beats(SCRIPT[0].0);
        let turn = tokens.beats(SCRIPT[1].0);
        let mid = menu(&motion, &tokens, turn).expect("going");
        assert!(mid.opacity() > 0.0 && mid.opacity() < 1.0, "{mid:?}");
        assert!(mid.bounds().w < whole.bounds().w);
        // ...and turns back from there, with no jump either side of the turn.
        let before = menu(&motion, &tokens, turn - ms(1)).expect("going");
        let after = menu(&motion, &tokens, turn + ms(1)).expect("back");
        assert!((after.opacity() - before.opacity()).abs() < 0.05);
        // Its way out is shorter than its way in, and within the constant tier.
        let tier = tokens.beats(tokens.tiers.constant.max_beats);
        assert!(menu(&motion, &tokens, tokens.beats(SCRIPT[2].0) + tier).is_none());
        assert!(menu(&motion, &tokens, close).is_some());
    }
}
