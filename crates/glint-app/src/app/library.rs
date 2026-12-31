//! The Clips tab's arrangement and search, as the user drives them:
//! the sort control and its popover, a choice taken and
//! written back to the config, the search in the Island, and a clip's opening
//! stamped with the wall clock the shell gave. Pure: the time comes in as `now`,
//! what should happen leaves as commands.

use glint_core::clock::Timestamp;
use glint_core::config::{Arrangement, Library};
use glint_core::ipc::Request;
use glint_core::library::ClipEdit;
use glint_core::tokens::Tokens;

use super::{App, Cmd, Key, Tab, cue};
use crate::arrange::{choices, take};
use crate::clips::Field;
use crate::settings::Section;
use crate::view::Layout;

impl App {
    /// The sort control pressed: its popover opens, or closes.
    pub(super) fn toggle_arranger(&mut self, now: Timestamp, tokens: &Tokens) -> Vec<Cmd> {
        let open = !self.arranger.open;
        self.arranger.set_open(open, &self.clips.prefs, now, tokens);
        if open {
            vec![Cmd::Cue(cue::SELECT)]
        } else {
            Vec::new()
        }
    }

    /// Closes the popover, if open, at `now`.
    pub(super) fn close_arranger(&mut self, now: Timestamp, tokens: &Tokens) {
        self.arranger
            .set_open(false, &self.clips.prefs, now, tokens);
    }

    /// Line `line` of the popover taken: applied at once, the cards and names gliding
    /// from where they are to where it puts them, and written back to the config.
    /// The popover stays, so both orders can be set in one visit.
    pub(super) fn arrange(
        &mut self,
        line: usize,
        now: Timestamp,
        layout: &Layout,
        tokens: &Tokens,
    ) -> Vec<Cmd> {
        let list = choices(&self.clips.prefs);
        let Some(&choice) = list.get(line) else {
            return Vec::new();
        };
        self.arranger.at = line;
        let Some(next) = take(&self.clips.prefs, choice) else {
            return Vec::new();
        };
        self.rearrange(next, now, layout, tokens)
    }

    /// The library arranged by `next`: what is on screen glides to its new place,
    /// the scroll kept on the first clip in view, and the config told.
    fn rearrange(
        &mut self,
        next: Library,
        now: Timestamp,
        layout: &Layout,
        tokens: &Tokens,
    ) -> Vec<Cmd> {
        self.clips_will_move(now, layout, tokens);
        self.clips.prefs = next;
        self.config.library = next;
        // The keyboard keeps its line, the list having grown or shrunk under it.
        let count = choices(&next).len();
        self.arranger.at = self.arranger.at.min(count.saturating_sub(1));
        self.clips_moved(layout.size, tokens);
        vec![
            Cmd::SetSection(Box::new(Section::Library(next))),
            Cmd::Cue(cue::SELECT),
        ]
    }

    /// The keys while the popover is open: Up and Down walk its lines, Enter or
    /// Space takes one, Escape or Tab closes it; everything else waits.
    pub(super) fn arranger_key(
        &mut self,
        key: Key,
        now: Timestamp,
        layout: &Layout,
        tokens: &Tokens,
    ) -> Vec<Cmd> {
        let count = choices(&self.clips.prefs).len();
        match key {
            Key::Up => self.arranger.step(false, count),
            Key::Down => self.arranger.step(true, count),
            Key::Enter | Key::Space => {
                let at = self.arranger.at;
                return self.arrange(at, now, layout, tokens);
            }
            Key::Escape | Key::Tab => self.close_arranger(now, tokens),
            _ => {}
        }
        Vec::new()
    }

    /// The search's clear action: the query goes, and the library comes back
    /// round the clip in view.
    pub(super) fn clear_search(
        &mut self,
        now: Timestamp,
        layout: &Layout,
        tokens: &Tokens,
    ) -> Vec<Cmd> {
        if self.clips.query.text.is_empty() && self.clips.draft.is_empty() {
            return Vec::new();
        }
        self.refiltered(now, layout, tokens, |clips| {
            clips.query.text.clear();
            clips.draft.clear();
            clips.draft_fresh = false;
        });
        vec![Cmd::Cue(cue::SELECT)]
    }

    /// The library filtered anew by `change` (a key in the search, Escape, the clear,
    /// a kind or the stars): the cards and names that stay glide from
    /// where they are drawn to their new places, retargeting any glide under way;
    /// those that arrive are simply there, with no entrance played; and the clip in
    /// view keeps its place on screen while it is still shown. A change that leaves
    /// the query as it was moves nothing.
    pub(super) fn refiltered<T>(
        &mut self,
        now: Timestamp,
        layout: &Layout,
        tokens: &Tokens,
        change: impl FnOnce(&mut crate::clips::Clips) -> T,
    ) -> T {
        let before = self.clips.query.clone();
        let out = change(&mut self.clips);
        // The layout is still last frame's, so what is drawn is read before the
        // new arrangement is made.
        if self.clips.query != before && self.library_shown() {
            self.clips_will_move(now, layout, tokens);
            self.clips_moved(layout.size, tokens);
            // What was picked may no longer show, and nothing unseen is acted on.
            self.clips.picked.clear();
        }
        out
    }

    /// The wall clock at `now`, ms since 1970 UTC, from the shell's last reading.
    pub fn unix_ms(&self, now: Timestamp) -> Option<i64> {
        let (at, unix_ms) = self.wall?;
        let since = i64::try_from(now.saturating_since(at).as_millis()).unwrap_or(i64::MAX);
        Some(unix_ms.saturating_add(since))
    }

    /// The clip `id` opened in the player at `now`: its opening is kept,
    /// shown at once and sent. A hover's preview never comes here.
    pub(super) fn viewed(&mut self, id: &str, now: Timestamp) -> Vec<Cmd> {
        let Some(unix_ms) = self.unix_ms(now) else {
            return Vec::new();
        };
        let edit = ClipEdit::Viewed(unix_ms);
        if let Some(entry) = self.clips.index.entries.iter_mut().find(|e| e.id == id) {
            edit.apply_to_entry(entry);
        }
        vec![Cmd::Ask(Request::EditClip {
            id: id.to_owned(),
            edit,
        })]
    }

    /// The library is about to be arranged anew: each card and game's
    /// name on screen will glide from where it is drawn now (mid-glide too, so a
    /// quick second change turns it from there), and the first clip in view is
    /// kept as the scroll's anchor.
    pub(super) fn clips_will_move(&mut self, now: Timestamp, layout: &Layout, tokens: &Tokens) {
        let l = &layout.clips;
        let mut cards = Vec::with_capacity(l.spots.len());
        for spot in &l.spots {
            if let Some(entry) = self.clips.index.entries.get(spot.entry) {
                let at = crate::clips_view::placed(self, tokens, entry, spot.rect, now);
                cards.push((entry.id.clone(), at));
            }
        }
        let names: Vec<(String, glint_ui::scene::Rect)> = l
            .headings
            .iter()
            .map(|(h, r, _)| {
                let crate::clips_view::Heading::Game(name) = h;
                let at = crate::clips_view::heading_at(self, tokens, name, *r, now);
                (name.clone(), at)
            })
            .collect();
        // Only what is drawn now glides; a card off screen that the change brings in
        // arrives in its place, never finishing an older glide.
        self.clips.glides.clear();
        self.clips.heading_glides.clear();
        self.clips.glide_from(&cards, &names, now);
        // The first clip whose card shows whole below the names, else the first.
        let (top, _) = l.clear;
        self.clips.anchor = l
            .spots
            .iter()
            .find(|s| s.rect.y >= top - 0.5)
            .or(l.spots.first())
            .and_then(|s| {
                let id = self.clips.index.entries.get(s.entry)?.id.clone();
                Some((id, s.rect.y))
            });
    }

    /// The library was arranged anew in a window `size` big: the scroll moves so
    /// the anchor clip stays where it was on screen (to the top when it is gone).
    pub(super) fn clips_moved(&mut self, size: (f64, f64), tokens: &Tokens) {
        let Some((id, was)) = self.clips.anchor.take() else {
            return;
        };
        let selected = self.clips.selected.replace(id);
        let l = Layout::new(self, size, tokens);
        self.clips.selected = selected;
        self.clips.scroll = match l.clips.chosen {
            Some(r) => (self.clips.scroll + r.y - was).clamp(0.0, l.clips.max_scroll()),
            None => 0.0,
        };
    }

    /// Whether the library is what the Clips tab shows: no clip open, first run
    /// over.
    pub fn library_shown(&self) -> bool {
        self.tab == Tab::Clips && self.first_run.is_none() && self.clips.showing().is_none()
    }

    /// Whether the library is searched: typed in, or a query kept.
    pub fn seeking(&self) -> bool {
        self.library_shown()
            && (self.clips.field == Some(Field::Search) || !self.clips.query.text.is_empty())
    }

    /// Whether the Island is grown into the library's search: while it is typed
    /// in, and in the other arrangements while a query is kept (there is no Island
    /// to hold it).
    pub fn seek_shows(&self) -> bool {
        self.library_shown()
            && (self.clips.field == Some(Field::Search)
                || !self.clips.query.text.is_empty()
                    && self.config.window.arrangement != Arrangement::Island)
    }

    /// The query the idle Island holds in place of its place's name: kept, not
    /// being typed.
    pub fn query_kept(&self) -> bool {
        self.seeking() && !self.seek_shows()
    }

    /// How grown the Island is into the library's search at `now`, 0 to 1.
    pub fn seek_openness(&self, now: Timestamp) -> f64 {
        self.seek.value(self.seek_shows(), now)
    }

    /// Ctrl+K or Ctrl+F over the library: typing goes into the Island's search,
    /// with what it holds; again, typing ends and the query is kept.
    pub(super) fn seek_key(&mut self) -> Vec<Cmd> {
        if self.clips.field == Some(Field::Search) {
            let dos = self.clips.commit();
            return self.run(dos);
        }
        if self.clips.field.is_some() {
            let dos = self.clips.commit();
            let mut out = self.run(dos);
            self.clips.type_in(Field::Search);
            out.push(Cmd::Cue(cue::SELECT));
            return out;
        }
        self.clips.type_in(Field::Search);
        vec![Cmd::Cue(cue::SELECT)]
    }
}
