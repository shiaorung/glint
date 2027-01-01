//! A newer Glint offered: a card over the window once Glint is open and nothing is in
//! the way, once for each release; and the update itself, one press from there. Pure.

use glint_core::clock::Timestamp;
use glint_core::ipc::ExportState;
use glint_core::tokens::Tokens;
use glint_ui::scene::Rect;

use super::{App, Cmd, Key, Mods, Msg, cue};
use crate::view::Target;

/// How far an update has come.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum Update {
    /// Not begun.
    #[default]
    Not,
    /// Its setup is on its way: this much of it is here, 0 to 1.
    Coming(f32),
    /// Its setup is here, and waits for what Glint is doing to end.
    Here,
    /// Its setup runs: it closes this Glint, and opens the new one.
    Runs,
}

/// What the shell says of an update under way.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Came {
    /// This much of its setup, 0 to 1.
    Share(f32),
    /// All of it, and it is Glint's own.
    Whole,
    /// It did not come, was not Glint's, or its setup did not run.
    Failed,
}

/// The newer Glint found, and its card.
#[derive(Clone, Debug, Default)]
pub struct Offer {
    /// Its release's tag, when the update check found one.
    pub tag: Option<String>,
    /// Its card is to come, once nothing is in the way.
    due: bool,
    /// Its card shows, since then.
    pub open: Option<Timestamp>,
    /// The update.
    pub update: Update,
    /// When it last failed, for the ember on its button.
    pub ember: Option<Timestamp>,
}

impl App {
    /// The update check found the release `tag`, to be offered (`ask`) unless it was
    /// answered before. Only kept while the check is on.
    pub(super) fn release_found(&mut self, tag: String, ask: bool) {
        if self.config.system.update_check {
            // A card that shows already says this one instead.
            self.offer.due = ask && self.offer.open.is_none();
            self.offer.tag = Some(tag);
        }
    }

    /// Once a frame: the card that is due comes. It comes by itself, so only where it
    /// breaks into nothing.
    pub(super) fn offer_due(&mut self, now: Timestamp) {
        let free = self.intro.is_none()
            && self.first_run.is_none()
            && self.clips.opened.is_none()
            && self.clips.field.is_none()
            && self.clips.picked.is_empty()
            && !self.palette.open
            && !self.arranger.open
            && self.menu.is_none()
            && self.context.is_none()
            && self.popover.is_none()
            && self.typing.is_none()
            && self.system.binding.is_none()
            && self.system.holding.is_none()
            && self.pressed.is_none()
            && !self.clips.reviewing();
        if self.offer.due && free && !self.update_waits() {
            self.show_offer(now);
        }
    }

    fn show_offer(&mut self, now: Timestamp) {
        (self.offer.due, self.offer.open) = (false, Some(now));
        (self.hover, self.under) = (Target::None, Target::None);
        self.focus = None;
    }

    /// Whether an update would break into something: a game recorded, its last moments
    /// still to be saved, or a render under way.
    pub fn update_waits(&self) -> bool {
        let busy = self.status.as_ref().is_some_and(|s| {
            let game = match &s.target {
                // The desktop has no program.
                Some(target) => !target.exe.is_empty(),
                None => s.buffer.span_ms > 0,
            };
            let render = s.export.as_ref().map(|e| &e.state);
            game || matches!(render, Some(ExportState::Running(_)))
        });
        busy && self.connected || self.sends_waiting()
    }

    /// Whether the card keeps `msg` from what is under it: nothing there is typed in or
    /// scrolled. Presses and keys go by the card's own.
    pub(super) fn offer_takes(&self, msg: &Msg) -> bool {
        self.offer.open.is_some()
            && matches!(
                msg,
                Msg::Scroll(_) | Msg::Wheel(_) | Msg::Sideways(_) | Msg::Text(_)
            )
    }

    /// What one of the offer's controls does: nothing, where `target` is not one.
    pub(super) fn offer_target(
        &mut self,
        target: Target,
        now: Timestamp,
        tokens: &Tokens,
    ) -> Vec<Cmd> {
        match target {
            Target::Release => {
                self.show_offer(now);
                vec![Cmd::Cue(cue::SELECT)]
            }
            Target::News => vec![Cmd::OpenRelease],
            Target::Later => self.leave_offer(),
            Target::Update => self.press_update(now, tokens),
            _ => Vec::new(),
        }
    }

    fn press_update(&mut self, now: Timestamp, tokens: &Tokens) -> Vec<Cmd> {
        // The card came by itself: a press right then was meant for what was there.
        let just = tokens.beats(tokens.tour.fly_beats);
        if (self.offer.open).is_some_and(|at| now.saturating_since(at) < just) {
            return Vec::new();
        }
        self.offer.ember = None;
        let (next, cmd) = match self.offer.update {
            Update::Not => (Update::Coming(0.0), Cmd::BringUpdate),
            Update::Coming(_) => (Update::Not, Cmd::LeaveUpdate),
            Update::Here => (Update::Runs, Cmd::RunUpdate),
            Update::Runs => return Vec::new(),
        };
        self.offer.update = next;
        vec![cmd, Cmd::Cue(cue::SELECT)]
    }

    /// The card goes, its release answered; one still coming is left.
    fn leave_offer(&mut self) -> Vec<Cmd> {
        if self.offer.update == Update::Runs {
            return Vec::new();
        }
        self.offer.open = None;
        self.focus = None;
        let mut out = vec![Cmd::Cue(cue::SELECT)];
        if matches!(self.offer.update, Update::Coming(_)) {
            self.offer.update = Update::Not;
            out.push(Cmd::LeaveUpdate);
        }
        out.extend(self.offer.tag.clone().map(Cmd::Offered));
        out
    }

    /// The shell says how the update goes. One that was left is not heard of again.
    pub(super) fn update_came(&mut self, came: Came, now: Timestamp) -> Vec<Cmd> {
        match (self.offer.update, came) {
            (Update::Coming(_), Came::Share(share)) => {
                self.offer.update = Update::Coming(share);
                Vec::new()
            }
            // A game begun meanwhile is not broken into: it waits for another press.
            (Update::Coming(_), Came::Whole) if self.update_waits() => {
                self.offer.update = Update::Here;
                Vec::new()
            }
            (Update::Coming(_), Came::Whole) => {
                self.offer.update = Update::Runs;
                vec![Cmd::RunUpdate]
            }
            (Update::Coming(_) | Update::Runs, Came::Failed) => {
                (self.offer.update, self.offer.ember) = (Update::Not, Some(now));
                vec![Cmd::Cue(cue::FAILED)]
            }
            (_, Came::Share(_) | Came::Whole | Came::Failed) => Vec::new(),
        }
    }

    /// A key while the card shows: Escape leaves it, Tab and the arrows walk its
    /// buttons, and Enter or Space presses the one the keyboard is on.
    pub(super) fn offer_key(
        &mut self,
        key: Key,
        mods: Mods,
        now: Timestamp,
        order: &[(Rect, Target)],
        tokens: &Tokens,
    ) -> Vec<Cmd> {
        match key {
            Key::Escape => return self.leave_offer(),
            Key::Tab => self.tab_on(order, mods.shift),
            Key::Left | Key::Right => self.tab_on(order, key == Key::Left),
            Key::Enter | Key::Space => {
                if let Some(focus) = self.focus {
                    if !crate::able::can(self, focus) {
                        return vec![Cmd::Cue(cue::FAILED)];
                    }
                    return self.offer_target(focus, now, tokens);
                }
            }
            _ => {}
        }
        Vec::new()
    }
}
