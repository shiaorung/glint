//! What leaves animates. Every surface and mark that the state
//! shows and then removes goes through here, so its way out is as considered as its
//! way in:
//!
//! - The state changes at once; only the picture follows. What the state removed is
//!   drawn from what was last on screen of it (its items, frozen), going on
//!   `motion.presence.leave_spring`, which is shorter than any way in.
//! - It takes no input from the moment it starts to go: the layout no longer has it,
//!   so the keyboard's focus never lands on it and a press goes to what is under it.
//! - Turned back on its way, it comes back from where it is, its speed kept, with no
//!   restart, flicker or queue.
//! - Menus and popovers grow out of what opened them: from
//!   `motion.touch.open_from` of their size about the point nearest the hand, on
//!   `motion.touch.open_spring`, fading in, the shortest glint pass crossing their
//!   glass once; from the keys, faster. Marks (Studio's selection, the source pointed
//!   at) settle onto what they mark as hover does. Tips, pages, the undo toast and a
//!   first-run step draw their own way in; only their way out is this.
//!
//! In the view, each place that may show something ends with `Painter::present`:
//! what was drawn there since its mark is kept for when it goes and grown on its way
//! in, and whatever of that place is going is drawn under it. A place that is not
//! drawn in a frame leaves nothing behind to go.
//!
//! Pure: what is open, where the hand is and the time come in; levels go out. The
//! view keeps a copy of what it drew of each thing, renewed only when the drawing
//! changes.

use std::cell::RefCell;

use glint_core::clock::Timestamp;
use glint_core::tokens::{SpringParams, Tokens};
use glint_ui::motion::presence::{Level, Way, draw};
use glint_ui::motion::{Glint, GlintKind, GlintSample};
use glint_ui::scene::Item;

use crate::field::Field;
use crate::view::Target;

/// What may be shown over or in the window and go, by what it is rather than what
/// it shows.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Open {
    /// A field's menu.
    Menu(Field),
    /// One of Studio's popovers, by its kind.
    Popover(std::mem::Discriminant<crate::app::Popover>),
    /// A right-click's menu.
    Context,
    /// The editor's transition menu.
    Knob,
    /// The open clip's export panel, while it can be drawn: its clip
    /// open on Clips and not closing. It comes on its own spring.
    Export,
    /// A drag's readout on the editor's ruler, and its snap guide.
    Readout,
    /// Studio's selection lens, by the source it is for.
    Lens(usize),
    /// Studio's selected source's box, its handles and its turn handle.
    Selection(usize),
    /// The source a press would take, outlined.
    Pointed(usize),
    /// A strip's exact gain over its fader, by the strip: while the fader is held,
    /// focused or under the hand.
    Gain(usize),
    /// A tip, by the control it names.
    Tip(Target),
    /// A settings page.
    Page(crate::system::Page),
    /// The undo toast, by when its clip was deleted.
    Toast(Timestamp),
    /// A page of the welcome: its step, and which question.
    Step(crate::app::FirstRun, usize),
    /// The words of a step of the guide.
    Words(usize),
    /// The card that offers a newer Glint.
    Offer,
}

/// The place in the view something of a kind is drawn at, where what of that kind
/// is going is drawn too.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Slot {
    /// A field's menu, over everything.
    Menu,
    /// Studio's popovers, over its panels.
    Popover,
    /// A right-click's menu.
    Context,
    /// The editor's transition menu.
    Knob,
    /// The export panel.
    Export,
    /// A drag's readout on the editor's ruler.
    Readout,
    /// Studio's selection lens.
    Lens,
    /// Studio's selected source's box.
    Selection,
    /// The source a press would take.
    Pointed,
    /// A strip's exact gain, over Studio's list.
    Gain,
    /// The tip, over all.
    Tip,
    /// A settings page.
    Page,
    /// The undo toast.
    Toast,
    /// A page of the welcome.
    Step,
    /// The words of a step of the guide.
    Words,
    /// The card that offers a newer Glint, over all.
    Offer,
}

/// How something comes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Entry {
    /// Out of what opened it: a menu or popover.
    Grows,
    /// Onto what it marks, as hover does.
    Marks,
    /// Its own way: only its way out is the presence's.
    Own,
}

impl Open {
    /// Whether `self` names the same thing as `other`: a tip is its control's
    /// whatever value a slider in it holds.
    pub fn is(&self, other: &Self) -> bool {
        match (self, other) {
            (Open::Tip(a), Open::Tip(b)) => a.same(*b),
            _ => self == other,
        }
    }

    /// The place it is drawn at.
    pub fn slot(&self) -> Slot {
        match self {
            Open::Menu(_) => Slot::Menu,
            Open::Popover(_) => Slot::Popover,
            Open::Context => Slot::Context,
            Open::Knob => Slot::Knob,
            Open::Export => Slot::Export,
            Open::Readout => Slot::Readout,
            Open::Gain(_) => Slot::Gain,
            Open::Lens(_) => Slot::Lens,
            Open::Selection(_) => Slot::Selection,
            Open::Pointed(_) => Slot::Pointed,
            Open::Tip(_) => Slot::Tip,
            Open::Page(_) => Slot::Page,
            Open::Toast(_) => Slot::Toast,
            Open::Step(..) => Slot::Step,
            Open::Words(_) => Slot::Words,
            Open::Offer => Slot::Offer,
        }
    }

    fn entry(&self) -> Entry {
        match self.slot() {
            Slot::Menu | Slot::Popover | Slot::Context | Slot::Knob | Slot::Lens => Entry::Grows,
            Slot::Selection | Slot::Pointed | Slot::Readout | Slot::Gain | Slot::Offer => {
                Entry::Marks
            }
            Slot::Export | Slot::Tip | Slot::Page | Slot::Toast | Slot::Step | Slot::Words => {
                Entry::Own
            }
        }
    }

    /// How it grows as it comes and shrinks as it goes, `from` where the hand was.
    fn way(&self, from: (f64, f64), tokens: &Tokens) -> Way {
        let open_from = tokens.motion.touch.open_from;
        let mark = Way::Middle {
            from: open_from,
            px: tokens.motion.presence.mark_px,
        };
        match self.slot() {
            Slot::Menu | Slot::Popover | Slot::Context | Slot::Knob | Slot::Lens => Way::From {
                point: from,
                from: open_from,
            },
            Slot::Selection | Slot::Toast | Slot::Export | Slot::Offer => mark,
            Slot::Pointed
            | Slot::Readout
            | Slot::Gain
            | Slot::Tip
            | Slot::Page
            | Slot::Step
            | Slot::Words => Way::Fade,
        }
    }

    /// The spring it comes on, from the keys or the hand.
    fn enter(&self, tokens: &Tokens, keys: bool) -> SpringParams {
        let m = &tokens.motion;
        tokens.spring(match self.entry() {
            Entry::Grows if keys => m.presence.keyboard_spring,
            Entry::Grows => m.touch.open_spring,
            Entry::Marks | Entry::Own => m.presence.mark_spring,
        })
    }
}

/// Everything shown or going, with how far, and what the view last drew of each.
#[derive(Clone, Debug, Default)]
pub struct Presence {
    all: Vec<Shown>,
    kept: Kept,
}

/// One thing shown, or going.
#[derive(Clone, Debug)]
struct Shown {
    what: Open,
    level: Level,
    /// Where the hand was when it opened: where it grows from and goes back to.
    from: (f64, f64),
    /// When it opened from nothing: its glint pass.
    at: Timestamp,
    reduced: bool,
    /// While it goes: its items as last drawn whole, and where and in what light
    /// they were drawn (a tab's, during its wipe).
    items: Vec<Item>,
    alpha: f64,
    offset: (f64, f64),
}

/// What the view last drew of each thing open, whole, and whether this frame drew
/// it. Written by the view, read when something goes.
#[derive(Clone, Debug, Default)]
struct Kept(RefCell<Vec<Drawn>>);

#[derive(Clone, Debug)]
struct Drawn {
    what: Open,
    items: Vec<Item>,
    alpha: f64,
    offset: (f64, f64),
    seen: bool,
}

impl Presence {
    /// What is open at `now` is `open`, with the hand at `pointer`; `keys` when the
    /// keyboard did it. What newly opened starts to come; what closed starts to go
    /// from what was last drawn of it (nothing, if it was not on screen); what
    /// closed on its way in, or opened on its way out, turns back from where it is.
    pub fn watch<I>(
        &mut self,
        open: I,
        pointer: (f64, f64),
        now: Timestamp,
        tokens: &Tokens,
        reduced: bool,
        keys: bool,
    ) where
        I: IntoIterator<Item = Open>,
        I::IntoIter: Clone,
    {
        let open = open.into_iter();
        let is_open = |w: &Open| open.clone().any(|o| o.is(w));
        let leave = tokens.spring(tokens.motion.presence.leave_spring);
        let kept = self.kept.0.get_mut();
        // What closed goes, from what was drawn of it last.
        self.all.retain_mut(|s| {
            if !s.level.shown() || is_open(&s.what) {
                return true;
            }
            match take(kept, &s.what) {
                Some(d) => {
                    s.items = d.items;
                    s.alpha = d.alpha;
                    s.offset = d.offset;
                    s.level.hide(now, leave);
                    true
                }
                // Never on screen: nothing to see go.
                None => false,
            }
        });
        // What came its own way and closed goes too, from what was drawn of it.
        let mut i = 0;
        while i < kept.len() {
            if is_open(&kept[i].what) {
                i += 1;
                continue;
            }
            let d = kept.remove(i);
            let mut level = Level::whole(leave);
            level.hide(now, leave);
            self.all.push(Shown {
                what: d.what,
                level,
                from: pointer,
                at: now,
                reduced,
                items: d.items,
                alpha: d.alpha,
                offset: d.offset,
            });
        }
        // What opened comes, or turns back. One shown under its key goes on as it
        // is, even where another under that key is still going (a source moved to
        // the place another's lens left).
        for what in open {
            if what.entry() == Entry::Own {
                continue;
            }
            let enter = what.enter(tokens, keys);
            let ours = |s: &Shown| s.what.is(&what) && s.what.entry() != Entry::Own;
            let at = self
                .all
                .iter()
                .position(|s| ours(s) && s.level.shown())
                .or_else(|| self.all.iter().position(|s| ours(s) && !s.level.gone(now)))
                .or_else(|| self.all.iter().position(ours));
            match at.map(|i| &mut self.all[i]) {
                Some(s) => {
                    s.what = what;
                    if !s.level.shown() {
                        s.level.show(now, enter);
                        s.items = Vec::new();
                    }
                }
                None => self.all.push(Shown {
                    what,
                    // Drawn already, before it was known to be open: it stays.
                    level: if kept.iter().any(|d| d.what.is(&what)) {
                        Level::whole(enter)
                    } else {
                        Level::coming(now, enter)
                    },
                    from: pointer,
                    at: now,
                    reduced,
                    items: Vec::new(),
                    alpha: 1.0,
                    offset: (0.0, 0.0),
                }),
            }
        }
        self.tick(now);
    }

    /// What was `was` is now `now`, the same thing under another key (Studio's lens
    /// and selection when the source moves forward or back): it goes on as it was,
    /// rather than going and coming again.
    pub fn rekey(&mut self, was: Open, now: Open) {
        for s in self
            .all
            .iter_mut()
            .filter(|s| s.what.is(&was) && s.level.shown())
        {
            s.what = now;
        }
        for d in self.kept.0.get_mut().iter_mut().filter(|d| d.what.is(&was)) {
            d.what = now;
        }
    }

    /// Once a frame: what has gone is let go.
    pub fn tick(&mut self, now: Timestamp) {
        self.all.retain(|s| s.level.shown() || !s.level.gone(now));
    }

    /// Whether anything is still coming or going at `now`, or its glint crossing.
    pub fn moving(&self, now: Timestamp, tokens: &Tokens) -> bool {
        self.all
            .iter()
            .any(|s| s.level.moving(now) || (s.level.shown() && glint(s, tokens, now).is_some()))
    }

    /// Whether something open at `slot` is still on its way in at `now`.
    pub fn coming(&self, slot: Slot, now: Timestamp) -> bool {
        self.all
            .iter()
            .any(|s| s.what.slot() == slot && s.level.shown() && s.level.moving(now))
    }

    /// How many things at `slot` are on their way out at `now`.
    pub fn going(&self, slot: Slot, now: Timestamp) -> usize {
        self.all
            .iter()
            .filter(|s| s.what.slot() == slot && !s.level.shown() && !s.level.gone(now))
            .count()
    }

    /// How shown `what` is at `now`, on its way in or out (the first, if it is going
    /// more than once): `None` when it is neither.
    pub fn level(&self, what: Open, now: Timestamp) -> Option<f64> {
        self.all
            .iter()
            .find(|s| s.what.is(&what) && !s.level.gone(now))
            .map(|s| s.level.value(now))
    }

    /// A frame starts: nothing is drawn yet.
    pub(crate) fn begin(&self) {
        for d in self.kept.0.borrow_mut().iter_mut() {
            d.seen = false;
        }
    }

    /// A frame ends: what it did not draw is no longer on screen, so it will leave
    /// nothing behind to go.
    pub(crate) fn end(&self) {
        self.kept.0.borrow_mut().retain(|d| d.seen);
    }

    /// `what` was drawn as `items` (whole, before its way in moves them), offset by
    /// `offset` in the light `alpha`: kept for when it goes. Only what changed is
    /// copied.
    pub(crate) fn keep(&self, what: Open, items: &[Item], alpha: f64, offset: (f64, f64)) {
        if items.is_empty() {
            return;
        }
        let mut kept = self.kept.0.borrow_mut();
        match kept.iter_mut().find(|d| d.what.is(&what)) {
            Some(d) => {
                d.what = what;
                d.seen = true;
                d.alpha = alpha;
                d.offset = offset;
                d.items.truncate(items.len());
                for (old, new) in d.items.iter_mut().zip(items) {
                    if old != new {
                        old.clone_from(new);
                    }
                }
                let have = d.items.len();
                d.items.extend_from_slice(&items[have..]);
            }
            None => kept.push(Drawn {
                what,
                items: items.to_vec(),
                alpha,
                offset,
                seen: true,
            }),
        }
    }

    /// Moves `items`, `what` as drawn now, to where its way in has it at `now`:
    /// grown and faded by its level, its glass crossed by the glint as it opens.
    pub(crate) fn enter(&self, what: Open, items: &mut [Item], now: Timestamp, tokens: &Tokens) {
        let Some(s) = self
            .all
            .iter()
            .find(|s| s.what.is(&what) && s.level.shown())
        else {
            return;
        };
        draw(
            items,
            s.level.value(now),
            s.what.way(s.from, tokens),
            s.reduced,
        );
        if let Some(pass) = glint(s, tokens, now) {
            for item in items.iter_mut() {
                if let Item::Glass {
                    glint: g @ None, ..
                } = item
                {
                    *g = Some(pass);
                }
            }
        }
    }

    /// What of `slot` is going at `now`, drawn where it last was (moved by however
    /// far its place has moved since, to `offset`) in the light `alpha`, shrunk and
    /// faded by how far it has gone. Empty (and nothing allocated) while nothing
    /// goes.
    pub(crate) fn leaving(
        &self,
        slot: Slot,
        alpha: f64,
        offset: (f64, f64),
        now: Timestamp,
        tokens: &Tokens,
    ) -> Vec<Item> {
        let mut out = Vec::new();
        for s in self
            .all
            .iter()
            .filter(|s| s.what.slot() == slot && !s.level.shown() && !s.level.gone(now))
        {
            let start = out.len();
            out.extend(s.items.iter().cloned().map(gone_from_hand));
            let drawn = &mut out[start..];
            let (dx, dy) = (offset.0 - s.offset.0, offset.1 - s.offset.1);
            if dx != 0.0 || dy != 0.0 {
                drawn.iter_mut().for_each(|i| i.shift(dx, dy));
            }
            draw(
                drawn,
                s.level.value(now),
                s.what.way(s.from, tokens),
                s.reduced,
            );
            let light = if s.alpha > 0.0 {
                (alpha / s.alpha).min(1.0)
            } else {
                1.0
            };
            if light < 1.0 {
                drawn.iter_mut().for_each(|i| i.fade(light));
            }
        }
        out
    }
}

/// The kept drawing of `what`, taken out.
fn take(kept: &mut Vec<Drawn>, what: &Open) -> Option<Drawn> {
    let i = kept.iter().position(|d| d.what.is(what))?;
    Some(kept.remove(i))
}

/// The shortest glint pass, crossing a menu's or popover's glass as it opens.
fn glint(s: &Shown, tokens: &Tokens, now: Timestamp) -> Option<GlintSample> {
    if s.what.entry() != Entry::Grows {
        return None;
    }
    let mut g = Glint::default();
    g.trigger(s.at, GlintKind::Selection, s.reduced);
    g.sample(tokens, now)
}

/// What goes is no control's any more: what the hand's light (a wash, a chosen
/// ground) and the keyboard's ring read as a live control's is named apart, so they
/// never take it for one. Everything else keeps its name.
fn gone_from_hand(mut item: Item) -> Item {
    let read = crate::touch::answers_hand(&item) || item.id() == "focus";
    if let Item::Fill { id, .. } = &mut item
        && read
    {
        *id = "leaving";
    }
    item
}

#[cfg(test)]
mod tests {
    use glint_ui::scene::{Rect, Surface};

    use super::*;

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

    const MENU: Rect = Rect {
        x: 100.0,
        y: 140.0,
        w: 200.0,
        h: 120.0,
    };

    /// One frame as the view draws it: `what` drawn at its place, if open.
    fn frame(p: &Presence, what: Option<Open>, now: Timestamp, tokens: &Tokens) -> Vec<Item> {
        p.begin();
        let mut items = Vec::new();
        if let Some(w) = what {
            items.push(glass(MENU));
            p.keep(w, &items, 1.0, (0.0, 0.0));
            p.enter(w, &mut items, now, tokens);
        }
        let mut out = p.leaving(Slot::Context, 1.0, (0.0, 0.0), now, tokens);
        out.extend(items);
        p.end();
        out
    }

    #[test]
    fn a_menu_grows_from_where_it_was_opened_and_is_whole_within_its_time() {
        let tokens = Tokens::builtin();
        let mut p = Presence::default();
        // Opened from its field, above it.
        p.watch(
            [Open::Context],
            (150.0, 130.0),
            ms(0),
            &tokens,
            false,
            false,
        );
        let items = frame(&p, Some(Open::Context), ms(0), &tokens);
        let b = items[0].bounds();
        let from = tokens.motion.touch.open_from;
        assert!((b.w - MENU.w * from).abs() < 1e-6, "{b:?}");
        // It grows from its top edge, nearest the hand: that edge stays put.
        assert!((b.y - MENU.y).abs() < 1e-6, "{b:?}");
        assert_eq!(items[0].opacity(), 0.0);
        // Within the popover range (140 to 180 ms) it is whole, give or
        // take its settle, and its glint has passed by its settle.
        let items = frame(&p, Some(Open::Context), ms(180), &tokens);
        assert!((items[0].bounds().w - MENU.w).abs() < 1.0);
        assert!(items[0].opacity() > 0.99);
        assert!(!p.moving(ms(1000), &tokens));
        // The same surface open across updates does not start again.
        p.watch([Open::Context], (0.0, 0.0), ms(1000), &tokens, false, false);
        assert!(!p.moving(ms(1000), &tokens));
    }

    #[test]
    fn a_closed_menu_goes_from_where_it_was_drawn_and_turns_back_from_where_it_is() {
        let tokens = Tokens::builtin();
        let mut p = Presence::default();
        p.watch(
            [Open::Context],
            (150.0, 130.0),
            ms(0),
            &tokens,
            false,
            false,
        );
        frame(&p, Some(Open::Context), ms(1000), &tokens);
        // Closed: drawn from what was last on screen, shrinking toward the hand
        // and fading; the state's change was at once.
        p.watch([], (900.0, 900.0), ms(1000), &tokens, false, false);
        assert_eq!(p.going(Slot::Context, ms(1000)), 1);
        let out = frame(&p, None, ms(1030), &tokens);
        assert_eq!(out.len(), 1);
        let (w, o) = (out[0].bounds().w, out[0].opacity());
        assert!(w < MENU.w && o > 0.0 && o < 1.0, "{w} {o}");
        assert!(
            (out[0].bounds().y - MENU.y).abs() < 1e-6,
            "back toward the hand"
        );
        assert_eq!(out[0].id(), "menu", "glass keeps its name");
        // Opened again on its way out: from where it is, no restart.
        p.watch([Open::Context], (0.0, 0.0), ms(1030), &tokens, false, false);
        assert_eq!(p.going(Slot::Context, ms(1030)), 0);
        let back = frame(&p, Some(Open::Context), ms(1030), &tokens);
        assert_eq!(back.len(), 1);
        assert!(
            (back[0].opacity() - o).abs() < 1e-9,
            "{} {o}",
            back[0].opacity()
        );
        assert!((back[0].bounds().w - w).abs() < 1e-9);
        // Closed and left: within the constant tier it has gone, and is let go.
        p.watch([], (0.0, 0.0), ms(2000), &tokens, false, false);
        let tier = tokens.beats(tokens.tiers.constant.max_beats).as_millis() as u64;
        assert!(frame(&p, None, ms(2000 + tier), &tokens).is_empty());
        assert!(!p.moving(ms(2000 + tier), &tokens));
        p.tick(ms(2000 + tier));
        assert!(p.all.is_empty());
    }

    #[test]
    fn what_was_never_on_screen_leaves_nothing_and_a_tip_goes_its_own_way_out() {
        let tokens = Tokens::builtin();
        let mut p = Presence::default();
        // Opened and closed with no frame between: nothing to see go.
        p.watch([Open::Knob], (0.0, 0.0), ms(0), &tokens, false, false);
        p.watch([], (0.0, 0.0), ms(10), &tokens, false, false);
        assert!(p.all.is_empty());
        // A tip draws its own way in; drawn, then closed, it goes from as drawn.
        let tip = Open::Tip(Target::Close);
        p.watch([tip], (0.0, 0.0), ms(0), &tokens, false, false);
        assert!(p.all.is_empty(), "its way in is its own");
        p.begin();
        p.keep(tip, &[glass(MENU)], 1.0, (0.0, 0.0));
        p.end();
        p.watch([], (0.0, 0.0), ms(100), &tokens, false, false);
        assert_eq!(p.going(Slot::Tip, ms(100)), 1);
        let out = p.leaving(Slot::Tip, 1.0, (0.0, 0.0), ms(130), &tokens);
        assert_eq!(out[0].bounds(), MENU, "a tip only fades");
        assert!(out[0].opacity() < 1.0);
        // Gone within the constant tier.
        let tier = tokens.beats(tokens.tiers.constant.max_beats).as_millis() as u64;
        assert_eq!(p.going(Slot::Tip, ms(100 + tier)), 0);
        // A frame that does not draw something open forgets it: off screen, it
        // leaves nothing to go.
        p.watch([tip], (0.0, 0.0), ms(1000), &tokens, false, false);
        p.begin();
        p.end();
        p.watch([], (0.0, 0.0), ms(1010), &tokens, false, false);
        assert_eq!(p.going(Slot::Tip, ms(1010)), 0);
    }

    #[test]
    fn a_menu_opened_from_a_popover_leaves_the_popover_as_it_is() {
        let tokens = Tokens::builtin();
        let mut p = Presence::default();
        let pop = Open::Popover(std::mem::discriminant(&crate::app::Popover::Words));
        let menu = Open::Menu(crate::field::Field::Clean);
        p.watch([pop], (0.0, 0.0), ms(0), &tokens, false, false);
        assert!(!p.moving(ms(1000), &tokens));
        // The menu comes; the popover under it does not grow again.
        p.watch([pop, menu], (0.0, 0.0), ms(1000), &tokens, false, false);
        assert_eq!(p.level(pop, ms(1010)), Some(1.0));
        assert!(p.level(menu, ms(1010)).is_some_and(|k| k < 1.0));
        // Nor when the menu goes.
        p.watch([pop], (0.0, 0.0), ms(2000), &tokens, false, false);
        assert_eq!(p.level(pop, ms(2010)), Some(1.0));
    }

    #[test]
    fn a_menu_from_the_keys_comes_faster_and_reduced_motion_only_fades() {
        let tokens = Tokens::builtin();
        let mut hand = Presence::default();
        let mut keys = Presence::default();
        hand.watch([Open::Knob], (0.0, 0.0), ms(0), &tokens, false, false);
        keys.watch([Open::Knob], (0.0, 0.0), ms(0), &tokens, false, true);
        let at = |p: &Presence| p.level(Open::Knob, ms(40)).unwrap_or(0.0);
        assert!(at(&keys) > at(&hand), "{} {}", at(&keys), at(&hand));
        let mut reduced = Presence::default();
        reduced.watch([Open::Knob], (150.0, 130.0), ms(0), &tokens, true, false);
        let mut items = vec![glass(MENU)];
        reduced.enter(Open::Knob, &mut items, ms(20), &tokens);
        assert_eq!(items[0].bounds(), MENU);
        assert!(items[0].opacity() < 1.0);
    }
}
