//! The review: opened after a game, Glint shows the clips made since the last review
//! alone and large, to keep, star or delete with a key each. A setting, off by
//! default; it never opens Glint by itself. Pure.

use glint_core::clock::Timestamp;
use glint_core::library::ClipId;
use glint_core::tokens::Tokens;

use super::{App, Cmd, Tab};
use crate::view::Layout;

/// What a review waits for once Glint is opened: it shows what the service has, not
/// what the app remembers.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Due {
    /// The service's status.
    Status,
    /// The library, asked for since.
    Library,
}

impl App {
    /// Glint was opened, by its start or anew, with no place asked for: a review comes
    /// once the service has said what there is.
    pub fn opened_to_look(&mut self) {
        let on = self.config.system.review && self.first_run.is_none();
        self.review = on.then_some(Due::Status);
    }

    /// The service said how things stand; `asked` when that sent for a newer library.
    pub(super) fn review_told(
        &mut self,
        asked: bool,
        now: Timestamp,
        layout: &Layout,
        tokens: &Tokens,
    ) -> Vec<Cmd> {
        match self.review {
            Some(Due::Status) if asked || !self.clips.fresh => {
                self.review = Some(Due::Library);
                Vec::new()
            }
            Some(Due::Status) => self.review_now(now, layout, tokens),
            Some(Due::Library) | None => Vec::new(),
        }
    }

    /// Shows the review, if there is anything to: not over an open clip, nor while a
    /// game is still on, whose clips are all shown after it.
    pub(super) fn review_now(
        &mut self,
        now: Timestamp,
        layout: &Layout,
        tokens: &Tokens,
    ) -> Vec<Cmd> {
        self.review = None;
        if self.captured_exe().is_some() || self.clips.showing().is_some() {
            return Vec::new();
        }
        // The first time, there is no last review: it starts from here.
        let Some(since) = self.reviewed_ms else {
            self.reviewed_ms = self.unix_ms(now);
            return Vec::new();
        };
        let newest = self.refiltered(now, layout, tokens, |clips| clips.review(since));
        let Some(newest) = newest else {
            return Vec::new();
        };
        self.reviewed_ms = Some(newest);
        self.switch(Tab::Clips, false, now, tokens)
    }

    /// The clips `ids` are decided: they leave the review, the cards after them close
    /// up, and the next is chosen, in view.
    pub(super) fn decide(
        &mut self,
        ids: &[ClipId],
        now: Timestamp,
        layout: &Layout,
        tokens: &Tokens,
    ) {
        self.refiltered(now, layout, tokens, |clips| clips.decided(ids));
        self.clips_show_selected(layout.size, tokens, Some(now));
    }
}
