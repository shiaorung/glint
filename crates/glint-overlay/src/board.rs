//! What the overlay shows at any moment, pure: events
//! go in with the time they happened, a [`Scene`] comes out for any later time, and
//! [`Board::idle`] says when nothing is left, so the window can hide and stop
//! drawing.
//!
//! - **A save** plays in the corner: the press starts it, the result (written,
//!   short, failed) arrives when the saver answers. As Convergence, into
//!   one card or round the orbit, whose clips the board remembers; or, with
//!   Convergence off, as the drawer card.
//! - **Every other event is a chip**: glass, a glyph, and a number or a name only
//!   where they are content. Chips stack outward from the corner. A newer chip
//!   pushes older ones along, and a leaving one lets them back, each by its own
//!   presence, so nothing jumps. The same event again restarts its stay instead of
//!   stacking.
//! - **The mini HUD**, when on, sits in the corner itself while capturing:
//!   a recording light, still, so it needs frames only when its state changes.
//! - **Holding the interact keys** stops anything from leaving, and the
//!   card and chips take clicks: [`Board::hit`] and [`Board::act`].

use std::borrow::Cow;
use std::time::Duration;

use glint_core::clock::Timestamp;
use glint_core::config::{Corner, Overlay};
use glint_core::events::{Hud, OverlayEvent};
use glint_core::ipc::Failure;
use glint_core::tokens::{EasingName, SpringName, Theme, Tokens};
use glint_ui::icons::{self, Icon};
use glint_ui::motion::{Changes, Glint, GlintKind, GlintSample, Rest, Spring, Tween};
use glint_ui::motions::convergence::Anchor;
use glint_ui::motions::orbit;
use glint_ui::motions::{Carry, Catch, CatchResult, Moment, Place, Plan, Saved, Style};
use glint_ui::scene::{Ink, Item, Light, Picture, Rect, Scene, Tone};
use glint_ui::sheet::raster::ink;
use glint_ui::strings;
use glint_ui::text::{Fonts, TextRun, Weight};

/// Most chips shown at once; older ones leave early.
pub const MAX_CHIPS: usize = 4;
/// Longest a save may take to answer before its catch gives up.
pub const SAVE_TIMEOUT: Duration = glint_ui::motions::GIVE_UP;
/// A save this much shorter than asked counts as short.
const SHORT_BY_MS: u64 = 500;

#[derive(Clone, Debug)]
struct CatchRun {
    start: Timestamp,
    plan: Plan,
    word: Option<&'static str>,
    /// A written clip's game and length, ms.
    caption: Option<(String, u64)>,
    /// A written clip's file, which a click on the card reveals.
    clip: Option<String>,
    reduced: bool,
}

impl CatchRun {
    /// A save pressed at `now` for `requested_ms`, with `held_ms` in the buffer.
    fn new(now: Timestamp, requested_ms: u64, held_ms: u64, hold: Duration, reduced: bool) -> Self {
        let seconds = |ms: u64| ms as f64 / 1000.0;
        Self {
            start: now,
            plan: Plan {
                requested_s: seconds(requested_ms),
                saved_s: seconds(requested_ms.min(held_ms)),
                result: None,
                unshown: None,
                hold,
                thumbnail: None,
                from_foot: false,
                carry: None,
            },
            word: None,
            caption: None,
            clip: None,
            reduced,
        }
    }

    /// Whether it waits for the save's answer.
    fn waiting(&self) -> bool {
        self.plan.result.is_none() && self.plan.unshown.is_none()
    }
}

#[derive(Clone, Debug)]
struct Chip {
    event: OverlayEvent,
    start: Timestamp,
    until: Timestamp,
    /// Sent away early (too many chips, or clicked): holding the keys keeps it no
    /// longer.
    forced: bool,
}

/// The mini HUD on the board: its state, when it arrived and when it began
/// to leave, and whether motion is reduced (its ring then only fades).
#[derive(Clone, Copy, Debug)]
struct HudRun {
    reading: Hud,
    start: Timestamp,
    until: Option<Timestamp>,
    reduced: bool,
    /// The state it last turned from, and when: its light hands over.
    was: Option<(Hud, Timestamp)>,
}

/// A place on the overlay that takes a click while its keys are held.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Hit {
    /// The catch's card, for a written clip.
    Card,
    /// A chip, by its event's name.
    Chip(&'static str),
}

/// What a click on the overlay asks for, beyond the overlay itself.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Action {
    /// What the retarget hotkey does: capture the focused window (wrong target's
    /// chip), or the game's display (the display offer's chip).
    Retarget,
    /// Show this clip's file in Explorer (the card).
    Reveal(String),
}

/// Everything on the overlay.
#[derive(Clone, Debug, Default)]
pub struct Board {
    /// A save as the drawer card (Convergence off).
    catch: Option<CatchRun>,
    /// A save as Convergence, and the clips round the orbit.
    moment: Moment,
    /// Its failure's word, if the failure has one.
    moment_word: Option<&'static str>,
    chips: Vec<Chip>,
    /// Reduced motion, as of the newest event: chips fade in place.
    reduced: bool,
    hud: Option<HudRun>,
    /// Since when the interact keys are held: nothing leaves meanwhile.
    held: Option<Timestamp>,
    /// How awake what takes a click is, 0 to 1: it wakes while the keys are held.
    wake: Option<Tween>,
    /// What the pointer is over, and since when: its light rises.
    hover: Option<(Hit, Timestamp)>,
    /// What it last left, and when: its light falls back.
    left: Option<(Hit, Timestamp)>,
    /// The last click, and when: what was clicked dips and springs back.
    pressed: Option<(Hit, Timestamp)>,
    /// Bumped by every change from outside, so a still board is drawn only when it
    /// changed (the HUD alone needs no frames).
    revision: u64,
}

/// The overlay's stage size, stage px: the save plus a column of chips, and a row for
/// the mini HUD when it is on, with room all round for a streak to set off in and a
/// chip to slide through. Its window reaches its display's corner.
pub fn stage(tokens: &Tokens, settings: &Overlay) -> (f64, f64) {
    let (w, h) = content(tokens, settings);
    let room = room(tokens, settings);
    (w + 2.0 * room, h + 2.0 * room)
}

/// The room round what the overlay shows, stage px: `inset` logical px at any size,
/// so it hugs its corner as closely however large it is drawn.
pub fn room(tokens: &Tokens, settings: &Overlay) -> f64 {
    tokens.overlay.inset / f64::from(settings.size.max(0.1))
}

/// How a save shows with `settings`: as Convergence into the orbit or one card, or
/// (`None`) as the drawer card.
fn style(settings: &Overlay) -> Option<Style> {
    if settings.orbit {
        Some(Style::Orbit)
    } else if settings.convergence {
        Some(Style::Card)
    } else {
        None
    }
}

/// The newest clip's card at rest, its size; and the room the save takes from the
/// corner (across, and up or down).
fn save_size(tokens: &Tokens, settings: &Overlay) -> ((f64, f64), (f64, f64)) {
    match style(settings) {
        Some(Style::Orbit) => {
            let card = tokens.motion.orbit.card;
            let (l, t, r, b) = orbit::reach(tokens);
            ((card[0], card[1]), (l + r, t + b))
        }
        Some(Style::Card) | None => {
            let card = Catch::stage(tokens);
            (card, card)
        }
    }
}

/// What the overlay shows, without the room round it.
fn content(tokens: &Tokens, settings: &Overlay) -> (f64, f64) {
    let chips = MAX_CHIPS as f64 * (tokens.overlay.chip + tokens.space.sm);
    let (_, (save_w, save_h)) = save_size(tokens, settings);
    (
        save_w.max(Catch::stage(tokens).0),
        save_h + tokens.space.sm + chips + hud_height(tokens, settings),
    )
}

/// The room the HUD takes at the corner, with its gap.
fn hud_height(tokens: &Tokens, settings: &Overlay) -> f64 {
    if settings.hud {
        tokens.overlay.hud + tokens.space.sm
    } else {
        0.0
    }
}

fn ms(d: Duration) -> f64 {
    d.as_secs_f64()
}

fn ramp(t: f64, length: f64) -> f64 {
    if length <= 0.0 {
        1.0
    } else {
        (t / length).clamp(0.0, 1.0)
    }
}

/// What a frame of the board is made of: items, and the places that take clicks.
struct Composed {
    items: Vec<Item>,
    regions: Vec<(Rect, Hit)>,
    size: (f64, f64),
}

impl Board {
    /// An empty board.
    pub fn new() -> Self {
        Self::default()
    }

    /// Changes so far; a still board needs drawing only when this moved.
    pub fn revision(&self) -> u64 {
        self.revision
    }

    /// `event` happened at `now`; `picture` is a saved clip's thumbnail, if read. One
    /// `settings` do not show is [`Board::unshown`].
    #[expect(
        clippy::wildcard_enum_match_arm,
        reason = "every other event is a chip"
    )]
    pub fn push(
        &mut self,
        event: OverlayEvent,
        picture: Option<Picture>,
        now: Timestamp,
        tokens: &Tokens,
        settings: &Overlay,
        reduced: bool,
    ) {
        if !settings.shows(event.name()) {
            self.unshown(&event, now, tokens);
            return;
        }
        self.revision += 1;
        let hold = Duration::from_secs_f32(settings.seconds.max(0.1));
        self.reduced = reduced;
        // What gave up waiting is over: its answer then arrives as a new one does.
        self.prune(now, tokens);
        // A result goes to the drawer card waiting for it; otherwise, as Convergence,
        // to the composition, pressed first if its press was not seen.
        let drawer = self.catch.as_ref().is_some_and(CatchRun::waiting);
        let moment = style(settings).filter(|_| !drawer);
        if let (Some(style), OverlayEvent::Saved { .. } | OverlayEvent::SaveFailed(_)) =
            (moment, &event)
            && !self.moment.waiting()
        {
            self.moment.press(tokens, now, style, reduced);
            self.moment_word = None;
        }
        match event {
            OverlayEvent::SavePressed {
                requested_ms,
                held_ms,
            } => {
                if let Some(style) = style(settings) {
                    self.catch = None;
                    self.moment.press(tokens, now, style, reduced);
                    self.moment_word = None;
                } else {
                    let mut run = CatchRun::new(now, requested_ms, held_ms, hold, reduced);
                    run.plan.carry = self.carry(now, tokens);
                    self.catch = Some(run);
                    self.moment = Moment::default();
                }
            }
            OverlayEvent::Saved {
                game,
                clip,
                duration_ms,
                ..
            } if moment.is_some() => {
                let saved = Saved {
                    picture,
                    caption: Some((game, duration_ms)),
                    file: (!clip.is_empty()).then_some(clip),
                };
                self.moment.saved(tokens, now, saved, hold);
            }
            OverlayEvent::SaveFailed(failure) if moment.is_some() => {
                self.moment_word = (failure == Failure::DiskFull).then_some(strings::DISK_FULL);
                self.moment.failed(tokens, now, hold);
            }
            OverlayEvent::Saved {
                duration_ms,
                requested_ms,
                game,
                clip,
                ..
            } => {
                let short = duration_ms + SHORT_BY_MS < requested_ms;
                let kind = if short {
                    CatchResult::Short
                } else {
                    CatchResult::Saved
                };
                let run = self.running_catch(now, requested_ms, duration_ms, hold, reduced);
                run.plan.saved_s = duration_ms as f64 / 1000.0;
                run.plan.thumbnail = picture;
                run.caption = Some((game, duration_ms));
                run.clip = (!clip.is_empty()).then_some(clip);
                run.plan.result = Some((kind, now.saturating_since(run.start)));
            }
            OverlayEvent::SaveFailed(failure) => {
                let run = self.running_catch(now, 1, 1, hold, reduced);
                run.word = (failure == Failure::DiskFull).then_some(strings::DISK_FULL);
                run.plan.result = Some((CatchResult::Failed, now.saturating_since(run.start)));
            }
            event => self.chip(event, now, now + hold),
        }
    }

    /// `event` shows as a chip from `now`, staying until `until`.
    fn chip(&mut self, event: OverlayEvent, now: Timestamp, until: Timestamp) {
        match self
            .chips
            .iter_mut()
            .find(|c| c.event.name() == event.name())
        {
            // The same event again: its stay restarts, with the new content.
            Some(chip) if chip.until > now && !chip.forced => {
                chip.event = event;
                chip.until = until;
            }
            _ => {
                self.chips.retain(|c| c.event.name() != event.name());
                self.chips.push(Chip {
                    event,
                    start: now,
                    until,
                    forced: false,
                });
                // Too many: the oldest leave now.
                let excess = self.chips.len().saturating_sub(MAX_CHIPS);
                for chip in self.chips.iter_mut().take(excess) {
                    chip.until = chip.until.min(now);
                    chip.forced = true;
                }
            }
        }
    }

    /// `event` came at `now` and is not to show: switched off, or over a game no window
    /// can draw on. A save it answers is over all the same, so what its press began
    /// leaves instead of waiting on.
    pub fn unshown(&mut self, event: &OverlayEvent, now: Timestamp, tokens: &Tokens) {
        if !matches!(
            event,
            OverlayEvent::Saved { .. } | OverlayEvent::SaveFailed(_)
        ) {
            return;
        }
        self.revision += 1;
        self.moment.unshown(tokens, now);
        if let Some(run) = self.catch.as_mut().filter(|c| c.waiting()) {
            run.plan.unshown = Some(now.saturating_since(run.start));
        }
    }

    /// The drawer card showing at `now`, as a new one pressed over it carries it on.
    fn carry(&self, now: Timestamp, tokens: &Tokens) -> Option<Carry> {
        let run = self.catch.as_ref()?;
        let t = now.saturating_since(run.start);
        (now < self.catch_ends(tokens)?)
            .then(|| Catch::new(CatchResult::Saved, run.reduced).carry(tokens, t, &run.plan))
    }

    /// The mini HUD's state from `now`, or `None` to take it away.
    pub fn hud(&mut self, reading: Option<Hud>, now: Timestamp, reduced: bool) {
        // One that stays leaves as motion is set by then.
        if let Some(run) = self.hud.as_mut().filter(|run| run.until.is_none()) {
            run.reduced = reduced;
        }
        match (reading, &mut self.hud) {
            (Some(r), Some(run)) if run.until.is_none() => {
                if run.reading == r {
                    return;
                }
                run.was = Some((run.reading, now));
                run.reading = r;
            }
            (Some(r), _) => {
                self.hud = Some(HudRun {
                    reading: r,
                    start: now,
                    until: None,
                    reduced,
                    was: None,
                });
            }
            (None, Some(run)) if run.until.is_none() => run.until = Some(now),
            (None, _) => return,
        }
        self.revision += 1;
    }

    /// The interact keys went down at `now`: nothing leaves until they come up.
    pub fn hold(&mut self, now: Timestamp, tokens: &Tokens) {
        if self.held.is_none() {
            self.held = Some(now);
            self.rouse(now, 1.0, tokens);
            self.revision += 1;
        }
    }

    /// Wakes what takes a click (`to` 1) or lets it settle (0), from wherever it is.
    fn rouse(&mut self, now: Timestamp, to: f64, tokens: &Tokens) {
        let curve = tokens.ease(EasingName::Standard);
        let mut wake = self.wake.unwrap_or_else(|| Tween::rest(0.0, curve));
        wake.go(now, to, tokens.beats(tokens.overlay.lift_beats), curve);
        self.wake = Some(wake);
    }

    /// The interact keys came up at `now`: everything that was staying gets back
    /// the time it was held, and carries on from where it was.
    pub fn release(&mut self, now: Timestamp, tokens: &Tokens) {
        if let Some(since) = self.held.take() {
            self.extend(since, now);
            self.rouse(now, 0.0, tokens);
            self.left = self.hover.take().map(|(hit, _)| (hit, now)).or(self.left);
            self.revision += 1;
        }
    }

    /// Whether anything takes a click at `now`: a chip or the catch. The HUD alone
    /// does not, so holding the keys over it leaves clicks to the game.
    pub fn interactive(&self, now: Timestamp, tokens: &Tokens) -> bool {
        self.at(now).events_on(now, tokens)
    }

    /// Whether the interact keys are held.
    pub fn held(&self) -> bool {
        self.held.is_some()
    }

    /// The pointer over the overlay in stage px at `now`, while the keys are held:
    /// what it comes onto lifts, what it leaves settles back.
    pub fn point(
        &mut self,
        pointer: Option<(f64, f64)>,
        now: Timestamp,
        tokens: &Tokens,
        settings: &Overlay,
        fonts: &mut Fonts,
    ) {
        let pointer = pointer.filter(|_| self.held.is_some());
        let hit = pointer.and_then(|p| self.hit(p, now, tokens, settings, fonts));
        if hit != self.hover.map(|(h, _)| h) {
            self.left = self.hover.map(|(h, _)| (h, now)).or(self.left);
            self.hover = hit.map(|h| (h, now));
            self.revision += 1;
        }
    }

    /// How lifted `hit` is at `now`, 0 to 1: rising while the pointer is on it,
    /// falling once it left (constant tier).
    fn lift(&self, hit: Hit, now: Timestamp, tokens: &Tokens) -> f64 {
        let length = ms(tokens.beats(tokens.overlay.lift_beats));
        let curve = tokens.ease(EasingName::Standard);
        let since = |at: Timestamp| curve.ease(ramp(ms(now.saturating_since(at)), length));
        match (self.hover, self.left) {
            (Some((h, at)), _) if h == hit => since(at),
            (_, Some((h, at))) if h == hit => 1.0 - since(at),
            _ => 0.0,
        }
    }

    /// What was clicked last, and its scale: it dips and springs back (not with
    /// reduced motion, which keeps only the light).
    fn dip(&self, tokens: &Tokens) -> Option<(Hit, Spring)> {
        let (hit, at) = self.pressed.filter(|_| !self.reduced)?;
        let mut spring = Spring::new(
            tokens.spring(SpringName::Snappy),
            Rest::UNIT,
            tokens.overlay.press,
        );
        spring.retarget(at, 1.0);
        Some((hit, spring))
    }

    /// The scale `hit` is at, at `now`.
    fn squish(&self, hit: Hit, now: Timestamp, tokens: &Tokens) -> f64 {
        self.dip(tokens)
            .filter(|(h, _)| *h == hit)
            .map_or(1.0, |(_, dip)| dip.value(now))
    }

    /// A plate's brightness for `hit` at `now`: awake while the keys are held, so what
    /// takes a click shows it, and lifted further under the pointer.
    fn lit(&self, hit: Hit, now: Timestamp, tokens: &Tokens) -> f64 {
        let o = &tokens.overlay;
        let awake = 1.0 + (o.awake - 1.0) * self.wake.map_or(0.0, |w| w.value(now));
        let lifted = 1.0 + (o.lift - 1.0) * self.lift(hit, now, tokens);
        awake.max(lifted)
    }

    /// The specular sweep across `hit` as the pointer comes onto it, unless
    /// motion is reduced.
    fn sweep(&self, hit: Hit, now: Timestamp, tokens: &Tokens) -> Option<GlintSample> {
        let (h, at) = self.hover?;
        if h != hit || self.reduced {
            return None;
        }
        let mut glint = Glint::default();
        glint.trigger(at, GlintKind::Selection, false);
        glint.sample(tokens, now)
    }

    /// Lengthens every stay that was running at `since` by the time held until `now`.
    fn extend(&mut self, since: Timestamp, now: Timestamp) {
        self.moment.extend(since, now);
        for chip in &mut self.chips {
            if chip.until > since && !chip.forced {
                chip.until = chip.until + now.saturating_since(chip.start.max(since));
            }
        }
        if let Some(run) = &mut self.catch
            && let Some((_, written)) = run.plan.result
        {
            let written = run.start + written;
            if written + run.plan.hold > since {
                run.plan.hold += now.saturating_since(written.max(since));
            }
        }
    }

    /// The board as it stands at `now`: while held, with every stay lengthened.
    fn at(&self, now: Timestamp) -> Cow<'_, Board> {
        match self.held {
            Some(since) if now > since => {
                let mut board = self.clone();
                board.extend(since, now);
                Cow::Owned(board)
            }
            _ => Cow::Borrowed(self),
        }
    }

    /// The catch to give a result to: the running one, or a new one for a result
    /// whose press the overlay did not see.
    fn running_catch(
        &mut self,
        now: Timestamp,
        requested_ms: u64,
        held_ms: u64,
        hold: Duration,
        reduced: bool,
    ) -> &mut CatchRun {
        // A finished catch gives way to a new one.
        if self.catch.as_ref().is_some_and(|c| !c.waiting()) {
            self.catch = None;
        }
        self.catch
            .get_or_insert_with(|| CatchRun::new(now, requested_ms, held_ms, hold, reduced))
    }

    fn catch_ends(&self, tokens: &Tokens) -> Option<Timestamp> {
        let run = self.catch.as_ref()?;
        let motion = Catch::new(CatchResult::Saved, run.reduced);
        Some(match motion.ends_at(tokens, &run.plan) {
            Some(end) => run.start + end,
            None => run.start + SAVE_TIMEOUT,
        })
    }

    fn chip_leave(tokens: &Tokens) -> Duration {
        tokens.beats(tokens.motion.catch.exit_beats)
    }

    fn enter(tokens: &Tokens) -> Duration {
        tokens.beats(tokens.tiers.common.max_beats * 2.0 / 3.0)
    }

    /// Whether the catch or a chip is on.
    fn events_on(&self, now: Timestamp, tokens: &Tokens) -> bool {
        let catch_on = self.catch_ends(tokens).is_some_and(|end| now < end);
        let leave = Self::chip_leave(tokens);
        catch_on
            || self.moment.shown(tokens, now)
            || self.chips.iter().any(|c| now < c.until + leave)
    }

    /// How long the HUD's light takes to turn from one state to the next (constant
    /// tier: it is a glance, not an event).
    fn hand_over(tokens: &Tokens) -> Duration {
        tokens.beats(tokens.tiers.constant.max_beats)
    }

    /// Whether the HUD is anywhere on the board at `now`.
    fn hud_on(&self, now: Timestamp, tokens: &Tokens) -> bool {
        self.hud.is_some_and(|run| {
            run.until
                .is_none_or(|until| now < until + Self::chip_leave(tokens))
        })
    }

    /// Whether nothing is left to show at `now`: the window can hide, and draw and
    /// wake no more.
    pub fn idle(&self, now: Timestamp, tokens: &Tokens) -> bool {
        let board = self.at(now);
        !board.events_on(now, tokens) && !board.hud_on(now, tokens)
    }

    /// When the picture seen at `seen` is next another one on its own: `seen` itself
    /// while something moves, else when the next thing begins to; `None` where it stands
    /// until something happens to the board.
    pub fn next_change(&self, seen: Timestamp, tokens: &Tokens) -> Option<Timestamp> {
        self.changes(tokens).next(seen)
    }

    /// Whether the picture at `now` is another than the one seen at `seen`, nothing
    /// having happened to the board between.
    pub fn changed(&self, seen: Timestamp, now: Timestamp, tokens: &Tokens) -> bool {
        self.changes(tokens).between(seen, now)
    }

    /// Everything on the board that moves, by when it does. A stay is still, and so is
    /// the HUD; while the keys are held nothing they keep has an end to its stay.
    fn changes(&self, tokens: &Tokens) -> Changes {
        let board = self.at(Timestamp::from_nanos(u64::MAX));
        let (enter, leave) = (Self::enter(tokens), Self::chip_leave(tokens));
        let mut out = Changes::default();
        if let Some(run) = &board.hud {
            out.over(run.start, enter);
            if let Some(until) = run.until {
                out.over(until, leave);
            }
            if let Some((_, turned)) = run.was {
                out.over(turned, Self::hand_over(tokens));
            }
        }
        for chip in &board.chips {
            out.over(chip.start, enter);
            out.over(chip.until, leave);
        }
        if let Some(run) = &board.catch {
            Catch::new(CatchResult::Saved, run.reduced)
                .changes(tokens, run.start, &run.plan, &mut out);
        }
        // The drawer card gone, the chips take its place.
        if let Some(end) = board.catch_ends(tokens) {
            out.over(end, Duration::ZERO);
        }
        board.moment.changes(tokens, &mut out);
        // What takes a click wakes, lifts under the pointer and dips to a click.
        let lift = tokens.beats(tokens.overlay.lift_beats);
        if let Some(wake) = &board.wake {
            out.tween(wake);
        }
        if let Some((hit, over)) = board.hover {
            let sweeps = hit == Hit::Card && !board.reduced;
            let sweep = Glint::duration(tokens, GlintKind::Selection, false);
            out.over(over, if sweeps { lift.max(sweep) } else { lift });
        }
        if let Some((_, left)) = board.left {
            out.over(left, lift);
        }
        if let Some((_, dip)) = board.dip(tokens) {
            out.spring(&dip);
        }
        out
    }

    /// Drops what has finished.
    pub fn prune(&mut self, now: Timestamp, tokens: &Tokens) {
        if self.held.is_some() {
            return;
        }
        if self.catch_ends(tokens).is_some_and(|end| now >= end) {
            self.catch = None;
        }
        self.moment.prune(tokens, now);
        let leave = Self::chip_leave(tokens);
        self.chips.retain(|c| now < c.until + leave);
        if self
            .hud
            .is_some_and(|run| run.until.is_some_and(|until| now >= until + leave))
        {
            self.hud = None;
        }
    }

    /// How present something is at `now`, 0 to 1: rising in from `start`, holding,
    /// falling out from `until`.
    fn presence(
        start: Timestamp,
        until: Option<Timestamp>,
        now: Timestamp,
        tokens: &Tokens,
    ) -> f64 {
        if now < start {
            return 0.0;
        }
        let enter = ms(Self::enter(tokens));
        let leave = ms(Self::chip_leave(tokens));
        let standard = tokens.ease(EasingName::Standard);
        let exit = tokens.ease(EasingName::Exit);
        let inn = standard.ease(ramp(ms(now.saturating_since(start)), enter));
        let out = match until {
            Some(until) if now > until => exit.ease(ramp(ms(now.saturating_since(until)), leave)),
            _ => 0.0,
        };
        inn * (1.0 - out)
    }

    fn chip_presence(chip: &Chip, now: Timestamp, tokens: &Tokens) -> f64 {
        Self::presence(chip.start, Some(chip.until), now, tokens)
    }

    /// The overlay at `now`, or `None` when nothing shows. `scale` is physical px per
    /// stage px (the display's scale times the size setting), for crisp glyphs.
    /// While the keys are held, the place under the pointer lifts: its light rises
    /// and a sweep crosses it; a click dips it and it springs back.
    pub fn scene(
        &self,
        now: Timestamp,
        tokens: &Tokens,
        settings: &Overlay,
        scale: f32,
        fonts: &mut Fonts,
    ) -> Option<Scene> {
        let composed = self.compose(now, tokens, settings, scale, fonts)?;
        let (w, h) = composed.size;
        Some(Scene::new(w, h, composed.items))
    }

    /// The places that take a click at `now`, stage px, with what each is.
    pub fn regions(
        &self,
        now: Timestamp,
        tokens: &Tokens,
        settings: &Overlay,
        fonts: &mut Fonts,
    ) -> Vec<(Rect, Hit)> {
        self.compose(now, tokens, settings, 1.0, fonts)
            .map(|c| c.regions)
            .unwrap_or_default()
    }

    /// What is under `point` (stage px) at `now`, if it takes a click.
    pub fn hit(
        &self,
        point: (f64, f64),
        now: Timestamp,
        tokens: &Tokens,
        settings: &Overlay,
        fonts: &mut Fonts,
    ) -> Option<Hit> {
        let composed = self.compose(now, tokens, settings, 1.0, fonts)?;
        composed
            .regions
            .iter()
            .rev()
            .find(|(r, _)| inside(r, point))
            .map(|(_, hit)| *hit)
    }

    /// A click on `hit` at `now`: a chip leaves (wrong target's and the display
    /// offer's also retarget, a picture's reveals it), the card reveals its clip.
    pub fn act(&mut self, hit: Hit, now: Timestamp) -> Option<Action> {
        self.revision += 1;
        self.pressed = Some((hit, now));
        match hit {
            Hit::Card => match &self.catch {
                Some(run) => run.clip.clone(),
                None => self.moment.front().and_then(|s| s.file.clone()),
            }
            .map(Action::Reveal),
            Hit::Chip(name) => {
                // A held board stands at its lengthened stays: the chip leaves from
                // where it stands, not from where it was when the keys went down.
                if let Some(since) = self.held {
                    self.extend(since, now);
                    self.held = Some(now);
                }
                let chip = self.chips.iter_mut().find(|c| c.event.name() == name)?;
                chip.until = chip.until.min(now);
                chip.forced = true;
                if let OverlayEvent::Screenshot { file, .. } = &chip.event {
                    return (!file.is_empty()).then(|| Action::Reveal(file.clone()));
                }
                matches!(name, "wrong_target" | "display").then_some(Action::Retarget)
            }
        }
    }

    #[expect(
        clippy::too_many_lines,
        clippy::cognitive_complexity,
        reason = "the overlay's layers, in the order they stack"
    )]
    fn compose(
        &self,
        now: Timestamp,
        tokens: &Tokens,
        settings: &Overlay,
        scale: f32,
        fonts: &mut Fonts,
    ) -> Option<Composed> {
        if self.idle(now, tokens) {
            return None;
        }
        let board = self.at(now);
        let (w, h) = content(tokens, settings);
        let (right, bottom) = match settings.corner {
            Corner::TopLeft => (false, false),
            Corner::TopRight => (true, false),
            Corner::BottomLeft => (false, true),
            Corner::BottomRight => (true, true),
        };
        let strength = f64::from(settings.opacity.clamp(0.0, 1.0));
        let mut items = Vec::new();
        let mut regions = Vec::new();
        let hud_h = hud_height(tokens, settings);

        // The mini HUD, in the corner itself.
        if settings.hud
            && let Some(run) = board.hud
        {
            let presence = Self::presence(run.start, run.until, now, tokens);
            if presence > 0.0 {
                let y = if bottom { h - tokens.overlay.hud } else { 0.0 };
                // Its ring draws itself on as it arrives and off as it leaves.
                let drawn = if run.reduced { 1.0 } else { presence };
                // A new state's light comes as the old one's goes; the lens stays.
                let curve = tokens.ease(EasingName::Standard);
                let k = run.was.map_or(1.0, |(_, at)| {
                    curve.ease(ramp(
                        ms(now.saturating_since(at)),
                        ms(Self::hand_over(tokens)),
                    ))
                });
                let place = (y, right, w);
                items.extend(hud(tokens, run.reading, place, (presence, drawn), (1.0, k)));
                if let Some((was, _)) = run.was.filter(|_| k < 1.0) {
                    items.extend(hud(tokens, was, place, (presence, drawn), (0.0, 1.0 - k)));
                }
            }
        }

        // The catch, past the HUD, its card in the corner's side; in a bottom corner it
        // opens from its foot.
        let mut catch_height = 0.0;
        if let Some(run) = &board.catch
            && now >= run.start
            && board.catch_ends(tokens).is_some_and(|end| now < end)
        {
            let motion = Catch::new(CatchResult::Saved, run.reduced);
            let t = now.saturating_since(run.start);
            let mut plan = run.plan.clone();
            plan.from_foot = bottom;
            let scene = motion.frame(tokens, t, &plan);
            let (card_w, card_h) = Catch::stage(tokens);
            let left = if right { w - card_w } else { 0.0 };
            let top = if bottom { h - hud_h - card_h } else { hud_h };
            let mut card = None;
            let mut words = 0.0;
            let mut ring = None;
            let mut failed = 0.0;
            let press = (
                self.lit(Hit::Card, now, tokens),
                self.squish(Hit::Card, now, tokens),
                self.sweep(Hit::Card, now, tokens),
            );
            for item in scene.items {
                let mut item = item;
                item.shift(left, top);
                press_card(&mut item, press);
                #[expect(
                    clippy::wildcard_enum_match_arm,
                    reason = "the words follow only the card, its scrim and its ring"
                )]
                match &item {
                    Item::Light {
                        id: "card",
                        light: Light::Plate { rect, .. },
                        opacity,
                    } => card = Some((*rect, *opacity)),
                    Item::Light {
                        id: "scrim",
                        opacity,
                        ..
                    } => words = *opacity,
                    Item::Light {
                        id: "ring track",
                        light: Light::Mark { cx, cy, radius, .. },
                        ..
                    } => ring = Some((*cx, *cy, *radius)),
                    Item::Light {
                        id: "card ember",
                        light: Light::Plate { toned, .. },
                        opacity,
                    } => failed = toned * opacity,
                    _ => {}
                }
                items.push(item);
            }
            let whole = Rect::new(left, top, card_w, card_h);
            if let Some((game, length)) = &run.caption
                && words > 0.0
            {
                items.extend(caption(tokens, fonts, scale, (game, *length), whole, words));
            }
            if run.clip.is_some()
                && let Some((rect, opacity)) = card
                && opacity > 0.0
                && words > 0.0
            {
                regions.push((rect, Hit::Card));
            }
            if let (Some(word), Some((cx, cy, radius)), true) = (run.word, ring, failed > 0.0) {
                let under = (cx, cy + radius + tokens.space.md);
                items.extend(word_items(
                    tokens,
                    fonts,
                    scale,
                    word,
                    under,
                    (failed, false),
                ));
            }
            catch_height = card_h + tokens.space.sm;
        }

        // The save as Convergence: the newest clip's card in the corner's
        // side, past the HUD; round the orbit, older clips recede inward and away
        // from the corner. The chips make way as it comes and close in as it goes.
        if board.moment.shown(tokens, now) {
            let ((cw, ch), (_, save_h)) = save_size(tokens, settings);
            let x = if right { w - cw } else { 0.0 };
            let y = if bottom { h - hud_h - ch } else { hud_h };
            let pad = room(tokens, settings);
            let place = Place {
                anchor: Anchor { right, bottom },
                card: Rect::new(x, y, cw, ch),
                room: (cw / 2.0 + pad, ch / 2.0 + hud_h + pad),
            };
            let frame = board.moment.frame(tokens, now, &place);
            let press = (
                self.lit(Hit::Card, now, tokens),
                self.squish(Hit::Card, now, tokens),
                self.sweep(Hit::Card, now, tokens),
            );
            for mut item in frame.items {
                press_card(&mut item, press);
                items.push(item);
            }
            let newest = board.moment.front();
            if let Some(front) = frame.front.filter(|f| f.words > 0.0) {
                if let Some((game, length)) = newest.and_then(|s| s.caption.as_ref()) {
                    let words = (game.as_str(), *length);
                    items.extend(caption(
                        tokens,
                        fonts,
                        scale,
                        words,
                        front.rect,
                        front.words,
                    ));
                }
                if newest.is_some_and(|s| s.file.is_some()) {
                    regions.push((front.rect, Hit::Card));
                }
            }
            if let (Some(word), Some(((cx, cy), strength))) = (board.moment_word, frame.word)
                && strength > 0.0
            {
                let under = (cx, cy + tokens.space.sm);
                items.extend(word_items(
                    tokens,
                    fonts,
                    scale,
                    word,
                    under,
                    (strength, true),
                ));
            }
            catch_height = frame.presence * (save_h + tokens.space.sm);
        }

        // The chips, stacked outward from the corner past the HUD and the catch: slim
        // pills of the quiet material, a glyph, a word, and a key as an outlined cap.
        let o = &tokens.overlay;
        let row = o.chip;
        let step = row + tokens.space.sm;
        let slide = if board.reduced { 0.0 } else { tokens.space.md };
        let icon = o.chip_icon;
        let pad = o.chip_pad;
        let gap = o.chip_gap;
        for (i, chip) in board.chips.iter().enumerate() {
            let presence = Self::chip_presence(chip, now, tokens);
            if presence <= 0.0 {
                continue;
            }
            let pushed: f64 = board.chips[i + 1..]
                .iter()
                .map(|newer| Self::chip_presence(newer, now, tokens))
                .sum();
            let offset = hud_h + catch_height + pushed * step;
            let y = if bottom { h - offset - row } else { offset };
            let (glyph, label) = chip_content(&chip.event);
            let mut shape = |text: &str, size: f64| {
                let line = tokens.type_.line as f32;
                fonts.layout(text, size as f32, Weight::Medium, line, scale)
            };
            // The one action an event offers, as its key (wrong target: retarget). It
            // keeps its room; the name takes what is left, so the chip stays whole.
            let key_pad = o.chip_gap;
            let room = w - 2.0 * pad - icon;
            let key = chip_key(&chip.event).and_then(|k| {
                shorten(k, room - gap - 2.0 * key_pad, |t| {
                    shape(t, tokens.type_.label)
                })
            });
            let key_w = key
                .as_ref()
                .map_or(0.0, |k| gap + f64::from(k.width) + 2.0 * key_pad);
            let text = label
                .and_then(|l| shorten(&l, room - key_w - gap, |t| shape(t, tokens.type_.body)));
            let text_w = text.as_ref().map_or(0.0, |t| gap + f64::from(t.width));
            let chip_w = pad + icon + text_w + key_w + pad;
            let inward = (1.0 - presence) * slide;
            let x = if right { w - chip_w + inward } else { -inward };
            let rect = Rect::new(x, y, chip_w, row);
            if !chip.forced {
                regions.push((rect, Hit::Chip(chip.event.name())));
            }
            let hit = Hit::Chip(chip.event.name());
            let tone = chip_tone(&chip.event);
            items.push(Item::Light {
                id: "chip",
                light: Light::Plate {
                    rect,
                    radius: row / 2.0,
                    scale: board.squish(hit, now, tokens),
                    body: 1.0,
                    edge: 1.0,
                    toned: 0.0,
                    brightness: board.lit(hit, now, tokens),
                    tone,
                    glint: None,
                },
                opacity: presence,
            });
            let center = (x + pad + icon / 2.0, y + row / 2.0);
            match glyph {
                // A warning's glyph is the gold; the pill stays quiet.
                Glyph::Icon(glyph) => {
                    let place = (center, icon);
                    items.extend(glyph_item(tokens, scale, glyph, place, tone, presence));
                }
                // The buffer as a ring, as the HUD's is.
                Glyph::Ring(full) => items.push(Item::Light {
                    id: "chip ring",
                    light: Light::Mark {
                        cx: center.0,
                        cy: center.1,
                        radius: o.hud_ring,
                        width: o.hud_line,
                        start_turn: 0.0,
                        sweep_turn: 1.0,
                        tone: Tone::Accent,
                    },
                    opacity: presence * o.mark * if full { 1.0 } else { tokens.look.ring_rest },
                }),
            }
            let mut pen = x + pad + icon;
            if let Some(run) = text {
                pen += gap;
                let advance = f64::from(run.width);
                items.push(Item::Text {
                    id: "chip text",
                    x: pen,
                    y: y + (row - f64::from(run.height)) / 2.0,
                    run,
                    ink: Ink::Primary,
                    opacity: presence,
                });
                pen += advance;
            }
            if let Some(run) = key {
                let cap_h = f64::from(run.height) + key_pad;
                let cap = Rect::new(
                    pen + gap,
                    y + (row - cap_h) / 2.0,
                    f64::from(run.width) + 2.0 * key_pad,
                    cap_h,
                );
                items.push(Item::Fill {
                    id: "chip key",
                    rect: cap,
                    radius: o.cap_radius,
                    ink: Ink::Primary,
                    opacity: presence * o.cap_edge,
                    stroke: 1.0,
                    turn: None,
                });
                items.push(Item::Text {
                    id: "chip key text",
                    x: cap.x + key_pad,
                    y: cap.y + (cap_h - f64::from(run.height)) / 2.0,
                    run,
                    ink: Ink::Secondary,
                    opacity: presence,
                });
            }
        }

        // Everything moves in past the room round it.
        let pad = room(tokens, settings);
        for item in &mut items {
            item.fade(strength);
            item.shift(pad, pad);
        }
        for (rect, _) in &mut regions {
            rect.x += pad;
            rect.y += pad;
        }
        Some(Composed {
            items,
            regions,
            size: stage(tokens, settings),
        })
    }
}

fn inside(r: &Rect, (x, y): (f64, f64)) -> bool {
    x >= r.x && x < r.x + r.w && y >= r.y && y < r.y + r.h
}

/// A failure's word, centred under `(cx, top)`.
fn word_items(
    tokens: &Tokens,
    fonts: &mut Fonts,
    scale: f32,
    word: &str,
    (cx, top): (f64, f64),
    (opacity, pill): (f64, bool),
) -> Vec<Item> {
    let run = fonts.layout(
        word,
        tokens.type_.body as f32,
        Weight::Medium,
        tokens.type_.line as f32,
        scale,
    );
    let (w, h) = (f64::from(run.width), f64::from(run.height));
    let o = &tokens.overlay;
    let mut items = Vec::new();
    // With no card round it, a pill of the quiet material, as a chip's, so it reads
    // on snow.
    if pill {
        let rect = Rect::new(cx - w / 2.0 - o.chip_pad, top, w + 2.0 * o.chip_pad, o.chip);
        items.push(Item::Light {
            id: "failure pill",
            light: Light::Plate {
                rect,
                radius: o.chip / 2.0,
                scale: 1.0,
                body: 1.0,
                edge: 1.0,
                toned: 0.0,
                brightness: 1.0,
                tone: Tone::Warm,
                glint: None,
            },
            opacity,
        });
    }
    let y = if pill { top + (o.chip - h) / 2.0 } else { top };
    items.push(Item::Text {
        id: "failure word",
        x: cx - w / 2.0,
        y,
        run,
        ink: Ink::Primary,
        opacity,
    });
    items
}

/// A glyph `icon` px across at `center`: the overlay's ink, or the gold for a
/// warning.
fn glyph_item(
    tokens: &Tokens,
    scale: f32,
    glyph: Icon,
    (center, icon): ((f64, f64), f64),
    tone: Tone,
    opacity: f64,
) -> Option<Item> {
    let (c, a) = match tone {
        Tone::Accent | Tone::Plain => ink(tokens, Theme::Dark, Ink::Primary),
        Tone::Warm => (tokens.island_theme(Theme::Dark).warm, 1.0),
    };
    let px = (icon * f64::from(scale)).round() as u32;
    let picture = icons::picture(glyph, px, [c.r, c.g, c.b, (a * 255.0) as u8])?;
    Some(picture_at("chip glyph", picture, (center, icon), opacity))
}

/// `picture` drawn `size` px square about `center`, as a glyph is: no cut, blur
/// or turn.
pub(crate) fn picture_at(
    id: &'static str,
    picture: Picture,
    (center, size): ((f64, f64), f64),
    opacity: f64,
) -> Item {
    Item::Image {
        id,
        rect: Rect::centered(center.0, center.1, size, size),
        chamfer: 0.0,
        radius: 0.0,
        picture,
        opacity,
        blur: 0.0,
        clip: None,
        uv: glint_ui::scene::WHOLE,
        turn: None,
        on_picture: false,
    }
}

/// The mini HUD: a recording light in the corner, as
/// ShadowPlay's indicator is. A small disc of the quiet material holding the record
/// mark: a thin ring round a dot. While something needs a look the ring breaks at its
/// two sides and turns the gold: shape and color, not words. It is still: drawn when
/// its state changes, never on a timer. `drawn` is how much of its ring is drawn, 0
/// to 1: it closes clockwise as it arrives, as a recording begins. `body` is the
/// disc's and `light` how much of this state's mark shows, so one state's mark can
/// hand over to the next's over one disc.
fn hud(
    tokens: &Tokens,
    state: Hud,
    (y, right, stage_w): (f64, bool, f64),
    (opacity, drawn): (f64, f64),
    (body, light): (f64, f64),
) -> Vec<Item> {
    let o = &tokens.overlay;
    let d = o.hud;
    let x = if right { stage_w - d } else { 0.0 };
    let (cx, cy) = (x + d / 2.0, y + d / 2.0);
    // The ring as arcs: whole, or broken at three and nine o'clock.
    let (tone, arcs) = match state {
        Hud::Live => (Tone::Accent, vec![(0.0, 1.0)]),
        Hud::Trouble => {
            let gap = tokens.overlay.gap / 2.0;
            let half = 0.5 - gap;
            (
                Tone::Warm,
                vec![(0.25 + gap / 2.0, half), (0.75 + gap / 2.0, half)],
            )
        }
    };
    let mut items = vec![Item::Light {
        id: "hud",
        light: Light::Plate {
            rect: Rect::new(x, y, d, d),
            radius: d / 2.0,
            scale: 1.0,
            body,
            edge: body,
            toned: 0.0,
            brightness: 1.0,
            tone,
            glint: None,
        },
        opacity,
    }];
    items.extend(
        arcs.into_iter()
            .map(|(start_turn, sweep_turn)| Item::Light {
                id: "hud ring",
                light: Light::Mark {
                    cx,
                    cy,
                    radius: o.hud_ring,
                    width: o.hud_line,
                    start_turn,
                    sweep_turn: sweep_turn * drawn,
                    tone,
                },
                opacity: opacity * light * o.mark,
            }),
    );
    items.push(Item::Light {
        id: "hud light",
        light: Light::Mark {
            cx,
            cy,
            radius: 0.0,
            width: 2.0 * o.hud_dot,
            start_turn: 0.0,
            sweep_turn: 1.0,
            tone,
        },
        opacity: opacity * light * o.mark,
    });
    items
}

/// A clip's length as minutes and seconds.
fn length_text(ms: u64) -> String {
    let s = (ms + 500) / 1000;
    format!("{}:{:02}", s / 60, s % 60)
}

/// `text` as `shape` lays it out; one wider than `room` gives way at its end, to an
/// ellipsis, and is `None` where not even a letter of it fits.
fn shorten(text: &str, room: f64, mut shape: impl FnMut(&str) -> TextRun) -> Option<TextRun> {
    let whole = shape(text);
    if f64::from(whole.width) <= room {
        return Some(whole);
    }
    let mut cut = |end: usize| shape(&format!("{}{}", &text[..end], strings::ELLIPSIS));
    let ends: Vec<usize> = text.char_indices().skip(1).map(|(end, _)| end).collect();
    let fit = ends.partition_point(|&end| f64::from(cut(end).width) <= room);
    (fit > 0).then(|| cut(ends[fit - 1]))
}

/// A written clip's game and length on its picture's foot, over the scrim: the game
/// at the left, giving way to the length at the right.
fn caption(
    tokens: &Tokens,
    fonts: &mut Fonts,
    scale: f32,
    (game, length): (&str, u64),
    card: Rect,
    opacity: f64,
) -> Vec<Item> {
    let inset = tokens.space.md;
    let gap = tokens.space.sm;
    let shape = |fonts: &mut Fonts, text: &str, weight| {
        fonts.layout(
            text,
            tokens.type_.body as f32,
            weight,
            tokens.type_.line as f32,
            scale,
        )
    };
    let length = shape(fonts, &length_text(length), Weight::Medium);
    let room = card.w - 2.0 * inset - f64::from(length.width) - gap;
    let name = shorten(game, room, |text| shape(fonts, text, Weight::SemiBold));
    let foot = card.y + card.h - inset;
    let mut items = Vec::new();
    if let Some(name) = name {
        items.push(Item::Text {
            id: "caption game",
            x: card.x + inset,
            y: foot - f64::from(name.height),
            run: name,
            ink: Ink::Primary,
            opacity,
        });
    }
    items.push(Item::Text {
        id: "caption length",
        x: card.x + card.w - inset - f64::from(length.width),
        y: foot - f64::from(length.height),
        run: length,
        ink: Ink::Secondary,
        opacity,
    });
    items
}

/// The card's lift and dip, on what the catch drew of it: its plates grow
/// and brighten, its picture grows with them, and a sweep crosses its top edge unless
/// a glint already does.
#[expect(
    clippy::wildcard_enum_match_arm,
    reason = "only the card's plates and picture press"
)]
fn press_card(item: &mut Item, (lit, squish, sweep): (f64, f64, Option<GlintSample>)) {
    match item {
        Item::Light {
            id: id @ ("card" | "card light" | "card ember"),
            light:
                Light::Plate {
                    scale,
                    brightness,
                    glint,
                    ..
                },
            ..
        } => {
            *scale *= squish;
            *brightness *= lit;
            if *id == "card light" && glint.is_none() {
                *glint = sweep;
            }
        }
        Item::Light {
            id: "scrim",
            light: Light::Scrim { rect, radius, .. },
            ..
        }
        | Item::Image {
            id: "thumb",
            rect,
            radius,
            ..
        } => {
            let (cx, cy) = rect.center();
            *rect = Rect::centered(cx, cy, rect.w * squish, rect.h * squish);
            *radius *= squish;
        }
        Item::Thumb {
            id: "thumb", scale, ..
        } => *scale *= squish,
        _ => {}
    }
}

/// A chip's light: warm where something needs a look, else the accent.
fn chip_tone(event: &OverlayEvent) -> Tone {
    match event {
        OverlayEvent::WrongTarget { .. }
        | OverlayEvent::DisplayOffer { .. }
        | OverlayEvent::LowDisk { .. }
        | OverlayEvent::DroppedFrames { .. }
        | OverlayEvent::Stalled
        | OverlayEvent::SilentTrack
        | OverlayEvent::BufferReset => Tone::Warm,
        OverlayEvent::Armed { .. }
        | OverlayEvent::BufferReady { .. }
        | OverlayEvent::SavePressed { .. }
        | OverlayEvent::Saved { .. }
        | OverlayEvent::SaveFailed(_)
        | OverlayEvent::Screenshot { .. }
        | OverlayEvent::Retargeted { .. }
        | OverlayEvent::MicMuted(_)
        | OverlayEvent::WebcamToggled(_) => Tone::Accent,
    }
}

/// A chip's glyph.
enum Glyph {
    Icon(Icon),
    /// A small ring: full (the buffer is ready) or empty (it was reset).
    Ring(bool),
}

/// The key for the action an event's chip offers, if any.
fn chip_key(event: &OverlayEvent) -> Option<&str> {
    let (OverlayEvent::WrongTarget { key, .. } | OverlayEvent::DisplayOffer { key, .. }) = event
    else {
        return None;
    };
    (!key.is_empty()).then_some(key)
}

/// A chip's glyph and its content, if any: a name or a number.
fn chip_content(event: &OverlayEvent) -> (Glyph, Option<String>) {
    match event {
        OverlayEvent::Armed { game } => (Glyph::Icon(Icon::Target), Some(game.clone())),
        OverlayEvent::Screenshot { game, .. } => (Glyph::Icon(Icon::Image), Some(game.clone())),
        OverlayEvent::Retargeted { game } => (Glyph::Icon(Icon::Retarget), Some(game.clone())),
        OverlayEvent::WrongTarget { focused, .. } => (
            Glyph::Icon(Icon::WrongTarget),
            Some(focused.trim_end_matches(".exe").to_owned()),
        ),
        OverlayEvent::DisplayOffer { game, .. } => (
            Glyph::Icon(Icon::Display),
            Some(game.trim_end_matches(".exe").to_owned()),
        ),
        OverlayEvent::BufferReady { seconds } => (Glyph::Ring(true), Some(seconds.to_string())),
        OverlayEvent::BufferReset => (Glyph::Ring(false), None),
        OverlayEvent::MicMuted(true) => (Glyph::Icon(Icon::MicOff), None),
        OverlayEvent::MicMuted(false) => (Glyph::Icon(Icon::Mic), None),
        OverlayEvent::WebcamToggled(true) => (Glyph::Icon(Icon::Camera), None),
        OverlayEvent::WebcamToggled(false) => (Glyph::Icon(Icon::CameraOff), None),
        OverlayEvent::SilentTrack => (Glyph::Icon(Icon::Silent), None),
        OverlayEvent::LowDisk { free_gb } => (
            Glyph::Icon(Icon::Disk),
            Some(format!("{free_gb} {}", strings::GIGABYTES)),
        ),
        OverlayEvent::DroppedFrames { count } => {
            (Glyph::Icon(Icon::Dropped), Some(count.to_string()))
        }
        OverlayEvent::Stalled => (Glyph::Icon(Icon::Stalled), None),
        // Saves play as the catch, never as chips.
        OverlayEvent::SavePressed { .. }
        | OverlayEvent::Saved { .. }
        | OverlayEvent::SaveFailed(_) => (Glyph::Icon(Icon::Clips), None),
    }
}
