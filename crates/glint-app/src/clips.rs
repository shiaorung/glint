//! The Clips tab's state and decisions, pure: the library as
//! last known (the cache first, then the service), the query, scrolling, the
//! selection, text being typed, the undo toast, and what is moving. Nothing here
//! touches a file or the pipe; requests leave as commands.
//!
//! - **The index** comes from the cache at start (first paint from cache),
//!   then from the service each time its revision moves.
//! - **Edits are shown at once** (a star, a title, tags, a delete) and sent; the
//!   service's next index confirms them.
//! - **Motion:** cards whose place changed glide there from where they were; a new
//!   clip lands; a deleted one collapses.

use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::sync::Arc;

use glint_core::clock::Timestamp;
use glint_core::config::Library;
use glint_core::ipc::Request;
use glint_core::library::{
    ClipEdit, ClipId, Entry, Index, Kind, Query, Section, arrange, fingerprint,
};
use glint_ui::scene::{Picture, Rect};

use crate::typed;

/// The arrangement last made, by what it was made from: the library's
/// fingerprint and the revision of the games' names it was shown by.
/// A frame whose library, query, arrangement and names did not change shows it
/// again without arranging or allocating.
#[derive(Clone, Debug, Default)]
pub struct Arranged(RefCell<Option<Memo>>);

#[derive(Clone, Debug)]
struct Memo {
    key: u64,
    /// The names' revision it was made with; `None`: the games' own names.
    names: Option<u64>,
    sections: Arc<[Section]>,
}

/// How each game is shown: the name for each, and the revision that changes
/// whenever a name does.
#[derive(Clone, Copy)]
pub struct Names<'n, 'a> {
    /// Changes whenever a name does.
    pub revision: u64,
    /// A clip's game's shown name.
    pub name: &'n dyn Fn(&'a Entry) -> &'a str,
}

impl Arranged {
    /// The sections of `entries` for `query` in `prefs`, each game shown by
    /// `names`: the last ones if nothing they were made from changed, else made
    /// again. `names: None` takes whatever names the last were made with (the
    /// entries' own when there were none).
    fn get<'a>(
        &self,
        entries: &'a [Entry],
        query: &Query,
        prefs: Library,
        names: Option<Names<'_, 'a>>,
    ) -> Arc<[Section]> {
        let key = fingerprint(entries, query, &prefs);
        if let Some(memo) = self.0.borrow().as_ref()
            && memo.key == key
            && names.is_none_or(|n| memo.names == Some(n.revision))
        {
            return Arc::clone(&memo.sections);
        }
        let own = |entry: &'a Entry| entry.game.as_str();
        let name = names.map_or(&own as &dyn Fn(&'a Entry) -> &'a str, |n| n.name);
        let sections: Arc<[Section]> = arrange(entries, query, &prefs, name).into();
        *self.0.borrow_mut() = Some(Memo {
            key,
            names: names.map(|n| n.revision),
            sections: Arc::clone(&sections),
        });
        sections
    }
}

/// A text field being typed in.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Field {
    /// The search.
    Search,
    /// The opened clip's title.
    Title,
    /// A new tag for the opened clip.
    Tag,
    /// The shape or the size the opened clip's picture is stretched to.
    Shape,
}

/// The clip opened in the player, and how it got there.
#[derive(Clone, Debug, PartialEq)]
pub struct Opened {
    /// Which clip.
    pub id: ClipId,
    /// When it opened.
    pub at: Timestamp,
    /// The card it grew from.
    pub from: Rect,
    /// From the keyboard: faster, no overshoot.
    pub keyboard: bool,
    /// Closing since then, back into its card.
    pub closing: Option<Timestamp>,
}

/// A delete that can be taken back.
#[derive(Clone, Debug, PartialEq)]
pub struct Toast {
    /// The clips, as they were.
    pub entries: Vec<Entry>,
    /// When they were deleted.
    pub at: Timestamp,
}

/// A card gliding from where it was to where it is now.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Glide {
    /// Where it was, on screen.
    pub from: Rect,
    /// When it left there.
    pub at: Timestamp,
}

/// A deleted card collapsing where it was.
#[derive(Clone, Debug, PartialEq)]
pub struct Collapse {
    /// The clip.
    pub entry: Entry,
    /// Where its card was.
    pub rect: Rect,
    /// Since when.
    pub at: Timestamp,
}

/// The Clips tab.
#[derive(Clone, Debug, Default)]
pub struct Clips {
    /// The library as last known.
    pub index: Index,
    /// The service has answered at least once (otherwise the index is the cache's).
    pub fresh: bool,
    /// What is shown.
    pub query: Query,
    /// The field being typed in, if any.
    pub field: Option<Field>,
    /// What has been typed in it.
    pub draft: String,
    /// What it holds shows chosen: the next key replaces it.
    pub draft_fresh: bool,
    /// How far down the list is scrolled, px.
    pub scroll: f64,
    /// The selected clip.
    pub selected: Option<ClipId>,
    /// Clips picked together (Ctrl and Shift), the selected one among them: what acts
    /// on one of them acts on all.
    pub picked: BTreeSet<ClipId>,
    /// Where the selection was in reading order when it was deleted: the arrows go
    /// on from there.
    gone: Option<usize>,
    /// The keys chose it (the arrows, the search's find): its card carries its
    /// lens while no other card is under the hand. A card the pointer chose keeps
    /// its accent edge but not its beads, so nothing waits on a card at rest.
    pub keyed: bool,
    /// The clip whose card the pointer is on, or on whose lens: the lens rides it
    /// rather than the selected one.
    pub lensed: Option<ClipId>,
    /// The clip in the player.
    pub opened: Option<Opened>,
    /// Thumbnails by path under the root (`None`: loading, or unreadable), at most
    /// `THUMBS_KEPT` read ones.
    pub thumbs: BTreeMap<String, Option<Picture>>,
    /// When each thumbnail was last on screen, in `want_thumbs` calls: past
    /// `THUMBS_KEPT`, the longest gone go first.
    thumbs_seen: HashMap<String, u64>,
    /// `want_thumbs` calls so far.
    thumbs_asked: u64,
    /// The thumbnails that could not be read: their cards show Glint's mark, where
    /// one still being read shows the quiet well alone.
    pub unreadable: BTreeSet<String>,
    /// The delete that can be taken back.
    pub toast: Option<Toast>,
    /// Cards moving to new places.
    pub glides: HashMap<ClipId, Glide>,
    /// Games' names moving to new places with their cards, by game.
    pub heading_glides: HashMap<String, Glide>,
    /// New clips landing.
    pub arrivals: HashMap<ClipId, Timestamp>,
    /// Deleted cards collapsing.
    pub collapses: Vec<Collapse>,
    /// The local date today and yesterday, `YYYY-MM-DD`.
    pub today: (String, String),
    /// The library revision last asked for.
    pub asked: Option<u64>,
    /// How the library is arranged: config's `[library]`, kept here
    /// as the tab shows it and written back when it changes.
    pub prefs: Library,
    /// The arrangement last made.
    pub arranged: Arranged,
    /// The clip the scroll keeps in place while the library is arranged anew,
    /// with where its card was on screen.
    pub anchor: Option<(ClipId, f64)>,
}

/// The way an arrow goes through the library's cards.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Way {
    /// The card before.
    Left,
    /// The card after.
    Right,
    /// The row above.
    Up,
    /// The row below.
    Down,
}

/// The place in reading order an arrow `way` goes to from `at`, in sections of
/// `lens` cards laid out in rows of `columns`, each section on rows of its own.
/// Left and Right go along the order; Up and Down to the row above or below, in the
/// same column, or its last card where it is shorter. With nowhere to go, `at`.
fn stepped(lens: &[usize], columns: usize, at: usize, way: Way) -> usize {
    let total: usize = lens.iter().sum();
    match way {
        Way::Left => return at.saturating_sub(1),
        Way::Right => return (at + 1).min(total.saturating_sub(1)),
        Way::Up | Way::Down => {}
    }
    // Each row's first place in the order, and its length.
    let mut rows: Vec<(usize, usize)> = Vec::new();
    let mut first = 0;
    for len in lens {
        for from in (0..*len).step_by(columns.max(1)) {
            rows.push((first + from, columns.max(1).min(len - from)));
        }
        first += len;
    }
    let Some(row) = rows.iter().position(|(f, n)| (*f..f + n).contains(&at)) else {
        return at;
    };
    let to = if way == Way::Up {
        row.checked_sub(1)
    } else {
        Some(row + 1)
    };
    let column = at - rows[row].0;
    to.and_then(|r| rows.get(r))
        .map_or(at, |(f, n)| f + column.min(n - 1))
}

/// What the Clips tab asks the app shell to do.
#[derive(Clone, Debug, PartialEq)]
pub enum Do {
    /// Ask the service.
    Ask(Request),
    /// Read a thumbnail (a path under the clip root).
    Thumb(String),
    /// Play a cue.
    Cue(&'static str),
}

/// Most a scroll can move at once, as a share of the view: a fast wheel never
/// skips a whole screen.
pub(crate) const SCROLL_MAX_SHARE: f64 = 0.9;

/// The most thumbnails kept read, about 0.5 MB each (the service's 480 by 270):
/// a library scrolled end to end keeps a few screens of them, not every one it
/// passed.
pub(crate) const THUMBS_KEPT: usize = 96;

impl Clips {
    /// The tab with the cached index, if any.
    pub fn new(cached: Option<Index>) -> Self {
        Self {
            index: cached.unwrap_or_default(),
            ..Self::default()
        }
    }

    /// The sections shown, in order, each game shown by `names`: the
    /// pipeline from the index through the query to the arrangement, made again
    /// only when one of them changed.
    pub fn sections_named<'a>(&'a self, names: Names<'_, 'a>) -> Arc<[Section]> {
        self.arranged
            .get(&self.index.entries, &self.query, self.prefs, Some(names))
    }

    /// The sections shown, as last laid out (each game by its own name before any
    /// layout).
    pub fn sections(&self) -> Arc<[Section]> {
        self.arranged
            .get(&self.index.entries, &self.query, self.prefs, None)
    }

    /// The entries shown, in reading order (section by section): what arrows move
    /// through.
    pub fn order(&self) -> Vec<usize> {
        self.sections()
            .iter()
            .flat_map(|s| s.entries.iter().copied())
            .collect()
    }

    /// The entry with `id`.
    pub fn entry(&self, id: &str) -> Option<&Entry> {
        self.index.get(id)
    }

    /// The service's library revision is `revision`: ask for the index if it moved.
    pub fn revision(&mut self, revision: u64) -> Vec<Do> {
        if self.asked == Some(revision) {
            return Vec::new();
        }
        self.asked = Some(revision);
        vec![Do::Ask(Request::Library)]
    }

    /// A new index from the service. `shown` is where each card was on screen, so
    /// moved cards glide and new ones land.
    pub fn take_index(&mut self, mut index: Index, now: Timestamp, shown: &[(ClipId, Rect)]) {
        index.sort();
        // A delete still on its toast stays out until the service agrees.
        if let Some(toast) = &self.toast {
            (index.entries).retain(|e| toast.entries.iter().all(|gone| gone.id != e.id));
        }
        if self.fresh {
            for entry in &index.entries {
                if self.index.get(&entry.id).is_none() {
                    self.arrivals.insert(entry.id.clone(), now);
                }
            }
        }
        self.glide_from(shown, &[], now);
        self.index = index;
        self.fresh = true;
        if self
            .selected
            .as_ref()
            .is_some_and(|s| self.index.get(s).is_none())
        {
            self.selected = None;
        }
        let index = &self.index;
        self.picked.retain(|id| index.get(id).is_some());
        self.review_left();
        // A name or a tag typed for a clip that went ends with it, or it would go on
        // taking every key, unseen.
        let typed = matches!(self.field, Some(Field::Title | Field::Tag | Field::Shape));
        if typed && self.titled().is_none_or(|id| self.index.get(&id).is_none()) {
            self.cancel();
        }
    }

    /// The list is about to change under the cards and names `cards` and `names`
    /// show, where they are on screen: each glides from there to its new place
    /// (space keeps its place).
    pub fn glide_from(
        &mut self,
        cards: &[(ClipId, Rect)],
        names: &[(String, Rect)],
        now: Timestamp,
    ) {
        for (id, rect) in cards {
            self.glides.insert(
                id.clone(),
                Glide {
                    from: *rect,
                    at: now,
                },
            );
        }
        for (game, rect) in names {
            self.heading_glides.insert(
                game.clone(),
                Glide {
                    from: *rect,
                    at: now,
                },
            );
        }
    }

    /// A thumbnail was read (or could not be).
    pub fn take_thumb(&mut self, path: String, picture: Option<Picture>) {
        if picture.is_some() {
            self.unreadable.remove(&path);
        } else {
            self.unreadable.insert(path.clone());
        }
        self.thumbs.insert(path, picture);
        self.let_thumbs_go(self.thumbs_asked);
    }

    /// Whether `entry` has no picture to show, ever: none was made, or it could
    /// not be read. One still being read is not.
    pub fn pictureless(&self, entry: &Entry) -> bool {
        entry
            .thumbnail
            .as_ref()
            .is_none_or(|path| self.unreadable.contains(path))
    }

    /// The thumbnails to read for these entries (the cards on screen).
    pub fn want_thumbs(&mut self, visible: &[usize]) -> Vec<Do> {
        self.thumbs_asked += 1;
        let now = self.thumbs_asked;
        let mut out = Vec::new();
        for &i in visible {
            let Some(path) = self.index.entries.get(i).and_then(|e| e.thumbnail.clone()) else {
                continue;
            };
            self.thumbs_seen.insert(path.clone(), now);
            if !self.thumbs.contains_key(&path) {
                self.thumbs.insert(path.clone(), None);
                out.push(Do::Thumb(path));
            }
        }
        self.let_thumbs_go(now);
        out
    }

    /// Past `THUMBS_KEPT` read thumbnails, those longest off screen are let go, to
    /// be read again if their cards come back. None on screen at `now` (the last
    /// `want_thumbs`) is, nor one still being read or unreadable (they hold no
    /// picture).
    fn let_thumbs_go(&mut self, now: u64) {
        let read = self.thumbs.values().filter(|p| p.is_some()).count();
        if read <= THUMBS_KEPT {
            return;
        }
        let mut gone: Vec<(u64, &String)> = self
            .thumbs
            .iter()
            .filter(|(_, p)| p.is_some())
            .map(|(path, _)| (self.thumbs_seen.get(path).copied().unwrap_or(0), path))
            .filter(|&(seen, _)| seen < now)
            .collect();
        gone.sort_unstable();
        let gone: Vec<String> = gone
            .into_iter()
            .take(read - THUMBS_KEPT)
            .map(|(_, path)| path.clone())
            .collect();
        for path in gone {
            self.thumbs.remove(&path);
            self.thumbs_seen.remove(&path);
        }
    }

    /// Scrolls by `dy` px within `0..=max` (the content's height past the view).
    pub fn scroll_by(&mut self, dy: f64, view: f64, max: f64) {
        let step = dy.clamp(-view * SCROLL_MAX_SHARE, view * SCROLL_MAX_SHARE);
        self.scroll = (self.scroll + step).clamp(0.0, max.max(0.0));
    }

    /// Shows clips or exports.
    pub fn show_kind(&mut self, kind: Kind) -> Vec<Do> {
        if self.query.kind == kind {
            return Vec::new();
        }
        self.query.kind = kind;
        self.query.among = None;
        self.scroll = 0.0;
        self.selected = None;
        vec![Do::Cue(crate::app::cue::SELECT)]
    }

    /// Starred only, or everything.
    pub fn toggle_starred(&mut self) -> Vec<Do> {
        self.query.favorites = !self.query.favorites;
        self.scroll = 0.0;
        vec![Do::Cue(crate::app::cue::SELECT)]
    }

    /// Sets apart the clips saved after `since` (ms since 1970 UTC), to keep, star or
    /// delete one by one, the newest chosen: when that was saved, or `None` with none.
    pub fn review(&mut self, since: i64) -> Option<i64> {
        let new = self.index.entries.iter().filter_map(|e| {
            let saved = e.started_unix_ms.saturating_add_unsigned(e.duration_ms);
            (e.kind == Kind::Clip && saved > since).then(|| (saved, e.id.clone()))
        });
        let (saved, ids): (Vec<i64>, BTreeSet<ClipId>) = new.unzip();
        let newest = saved.into_iter().max()?;
        self.query = Query {
            among: Some(ids),
            ..Query::default()
        };
        self.field = None;
        self.draft.clear();
        self.scroll = 0.0;
        self.choose_at(0);
        Some(newest)
    }

    /// Whether clips are under review.
    pub fn reviewing(&self) -> bool {
        self.query.among.is_some()
    }

    /// `ids` are decided: they leave the review and the next one is chosen in their
    /// place. The last ends it, and the library is back.
    pub fn decided(&mut self, ids: &[ClipId]) {
        if !self.reviewing() {
            return;
        }
        let is = |i: &usize| ids.contains(&self.index.entries[*i].id);
        let place = self.order().iter().position(is).or(self.gone);
        if let Some(among) = &mut self.query.among {
            among.retain(|id| !ids.contains(id));
        }
        self.review_left();
        if self.reviewing() {
            self.choose_at(place.unwrap_or(0));
        }
    }

    /// Ends the review once none of its clips are left.
    fn review_left(&mut self) {
        let Some(among) = &self.query.among else {
            return;
        };
        if among.iter().all(|id| self.index.get(id).is_none()) {
            self.query.among = None;
            self.scroll = 0.0;
        }
    }

    /// Chooses the clip at `place` in the order shown, or the last, as the keys do.
    fn choose_at(&mut self, place: usize) {
        let order = self.order();
        if let Some(&i) = order.get(place).or(order.last()) {
            let id = self.index.entries[i].id.clone();
            self.picked.clear();
            self.lensed = None;
            self.choose(&id, true);
        }
    }

    /// Picks the clip `id` as well, or no longer. `through`: every clip from the
    /// selected one to it, in the order shown, and no other.
    pub fn pick(&mut self, id: &str, through: bool) {
        self.keyed = false;
        if through {
            let order = self.order();
            let place = |id: &str| {
                let at = |i: &usize| self.index.entries[*i].id == id;
                order.iter().position(at)
            };
            let from = self.selected.as_deref().and_then(place).unwrap_or(0);
            let Some(to) = place(id) else { return };
            let ids = order[from.min(to)..=from.max(to)].iter();
            self.picked = ids.map(|&i| self.index.entries[i].id.clone()).collect();
            // The one it began at stays, so the next pick reaches from there.
            self.selected
                .get_or_insert_with(|| self.index.entries[order[from]].id.clone());
            return;
        }
        if self.picked.is_empty() {
            self.picked.extend(self.selected.clone());
        }
        if self.picked.remove(id) {
            if self.selected.as_deref() == Some(id) {
                self.selected = self.picked.last().cloned();
            }
        } else {
            self.picked.insert(id.to_owned());
            self.selected = Some(id.to_owned());
        }
    }

    /// Picks every clip shown.
    pub fn pick_all(&mut self) {
        let ids = self.order().into_iter();
        self.picked = ids.map(|i| self.index.entries[i].id.clone()).collect();
        if !(self.selected.as_ref()).is_some_and(|s| self.picked.contains(s)) {
            self.selected = self.picked.first().cloned();
        }
    }

    /// The clips an act on `id` is for, in the order shown: all those picked, where it
    /// is one of them.
    pub fn acting(&self, id: &str) -> Vec<ClipId> {
        if !self.picked.contains(id) {
            return vec![id.to_owned()];
        }
        let ids = self.order().into_iter().map(|i| &self.index.entries[i].id);
        ids.filter(|id| self.picked.contains(*id))
            .cloned()
            .collect()
    }

    /// Stars or unstars a clip, or those picked: starred unless they all are.
    pub fn toggle_star(&mut self, id: &str) -> Vec<Do> {
        let ids = self.acting(id);
        let starred = |id: &ClipId| self.index.get(id).is_none_or(|e| e.favorite);
        let edit = ClipEdit::Favorite(!ids.iter().all(starred));
        self.edit_each(&ids, |_| edit.clone(), crate::app::cue::SELECT)
    }

    /// Deletes a clip, or those picked, whose cards are at `cards`: they collapse, and
    /// a toast offers them back.
    pub fn delete(&mut self, id: &str, cards: &[(ClipId, Rect)], now: Timestamp) -> Vec<Do> {
        let ids = self.acting(id);
        let is = |i: &usize| ids.contains(&self.index.entries[*i].id);
        let place = self.order().iter().position(is);
        let (entries, kept) = std::mem::take(&mut self.index.entries)
            .into_iter()
            .partition::<Vec<Entry>, _>(|e| ids.contains(&e.id));
        self.index.entries = kept;
        if entries.is_empty() {
            return Vec::new();
        }
        for entry in &entries {
            if let Some((_, rect)) = cards.iter().find(|(id, _)| *id == entry.id) {
                self.collapses.push(Collapse {
                    entry: entry.clone(),
                    rect: *rect,
                    at: now,
                });
            }
        }
        if self.selected.as_ref().is_some_and(|s| ids.contains(s)) {
            self.selected = None;
            self.gone = place;
        }
        if self.opened.as_ref().is_some_and(|o| ids.contains(&o.id)) {
            self.opened = None;
        }
        self.picked.clear();
        let asks = entries.iter().map(|e| Request::DeleteClip(e.id.clone()));
        let mut out: Vec<Do> = asks.map(Do::Ask).collect();
        out.push(Do::Cue(crate::app::cue::DELETE));
        self.toast = Some(Toast { entries, at: now });
        out
    }

    /// Takes back the delete on the toast, while it lasts.
    pub fn undo(&mut self) -> Vec<Do> {
        let Some(toast) = self.toast.take() else {
            return Vec::new();
        };
        let ids: BTreeSet<ClipId> = toast.entries.iter().map(|e| e.id.clone()).collect();
        self.collapses.retain(|c| !ids.contains(&c.entry.id));
        self.selected = toast.entries.first().map(|e| e.id.clone());
        self.index.entries.extend(toast.entries);
        self.index.sort();
        // Back under review, if that is on.
        if let Some(among) = &mut self.query.among {
            among.extend(ids.iter().cloned());
        }
        let asks = ids.iter().cloned().map(Request::UndoDelete);
        let mut out: Vec<Do> = asks.map(Do::Ask).collect();
        out.push(Do::Cue(crate::app::cue::CONFIRM));
        if ids.len() > 1 {
            self.picked = ids;
        }
        out
    }

    /// Starts typing in `field`, with what it holds now. A clip gone from the library
    /// (deleted elsewhere while it is open) takes no name.
    pub fn type_in(&mut self, field: Field) {
        let clip = self.titled();
        let clip = clip.and_then(|id| self.index.get(&id));
        self.draft = match (&field, clip) {
            (Field::Search, _) => self.query.text.clone(),
            (Field::Title, Some(clip)) => clip.title.clone(),
            (Field::Tag | Field::Shape, Some(_)) => String::new(),
            (Field::Title | Field::Tag | Field::Shape, None) => return,
        };
        // A name shows chosen, so the first letter begins a new one; the search
        // goes on from what it held.
        self.draft_fresh = field == Field::Title && !self.draft.is_empty();
        self.field = Some(field);
    }

    /// The clip a title or tag is typed for: the open one, else the one selected
    /// in the library (renamed on its card).
    pub fn titled(&self) -> Option<String> {
        self.showing()
            .map(|o| o.id.clone())
            .or_else(|| self.selected.clone())
    }

    /// Text typed into the field.
    pub fn typed(&mut self, text: &str) {
        if self.field.is_none() {
            return;
        }
        typed::put(&mut self.draft, &mut self.draft_fresh, text);
        if self.field == Some(Field::Search) {
            self.query.text.clone_from(&self.draft);
            self.scroll = 0.0;
        }
    }

    /// Backspace in the field.
    pub fn backspace(&mut self) {
        typed::back(&mut self.draft, &mut self.draft_fresh);
        self.follow_draft();
    }

    /// The search is what its field holds.
    pub fn follow_draft(&mut self) {
        if self.field == Some(Field::Search) {
            self.query.text.clone_from(&self.draft);
        }
    }

    /// Enter: the field's text is kept (a title or a tag is sent).
    pub fn commit(&mut self) -> Vec<Do> {
        let Some(field) = self.field.take() else {
            return Vec::new();
        };
        let draft = std::mem::take(&mut self.draft);
        let Some(id) = self.titled() else {
            return Vec::new();
        };
        let confirm = crate::app::cue::CONFIRM;
        match field {
            // The editor keeps the shape.
            Field::Search | Field::Shape => Vec::new(),
            Field::Title => self.edit_each(&[id], |_| ClipEdit::Title(draft.clone()), confirm),
            // Each keeps its own beside the new one.
            Field::Tag => {
                let tagged = |e: &Entry| {
                    let mut tags = e.tags.clone();
                    tags.push(draft.clone());
                    ClipEdit::Tags(tags)
                };
                self.edit_each(&self.acting(&id), tagged, confirm)
            }
        }
    }

    /// Escape: the field's text is dropped (the search is cleared).
    pub fn cancel(&mut self) {
        if self.field.take() == Some(Field::Search) {
            self.query.text.clear();
        }
        self.draft.clear();
    }

    /// Takes a tag off a clip.
    pub fn untag(&mut self, id: &str, tag: usize) -> Vec<Do> {
        let Some(mut tags) = self.index.get(id).map(|e| e.tags.clone()) else {
            return Vec::new();
        };
        if tag >= tags.len() {
            return Vec::new();
        }
        tags.remove(tag);
        let edit = ClipEdit::Tags(tags);
        let id = id.to_owned();
        self.edit_each(&[id], |_| edit.clone(), crate::app::cue::CONFIRM)
    }

    /// Edits each of the clips `ids`, with one cue for them all.
    fn edit_each(
        &mut self,
        ids: &[ClipId],
        edit: impl Fn(&Entry) -> ClipEdit,
        cue: &'static str,
    ) -> Vec<Do> {
        let mut out = Vec::new();
        for id in ids {
            let Some(entry) = self.index.entries.iter_mut().find(|e| e.id == *id) else {
                continue;
            };
            let edit = edit(entry).tidied();
            edit.apply_to_entry(entry);
            let id = id.clone();
            out.push(Do::Ask(Request::EditClip { id, edit }));
        }
        if !out.is_empty() {
            out.push(Do::Cue(cue));
        }
        out
    }

    /// Moves the selection a card `way`, in a grid of `columns`: along the reading
    /// order, or to the row above or below as they are laid out. From where a
    /// deleted selection was, to its neighbour that way; else, with none, to the
    /// first.
    pub fn select_toward(&mut self, way: Way, columns: usize) -> Vec<Do> {
        let order = self.order();
        let Some(last) = order.len().checked_sub(1) else {
            return Vec::new();
        };
        let at = self
            .selected
            .as_ref()
            .and_then(|s| order.iter().position(|&i| self.index.entries[i].id == *s));
        let back = matches!(way, Way::Left | Way::Up);
        let next = match (at, self.gone.take()) {
            // What followed the one deleted has its place now.
            (None, Some(place)) => place.saturating_sub(usize::from(back)).min(last),
            (None, None) => 0,
            (Some(at), _) => {
                let lens: Vec<usize> = self.sections().iter().map(|s| s.entries.len()).collect();
                stepped(&lens, columns, at, way).min(last)
            }
        };
        let id = self.index.entries[order[next]].id.clone();
        self.keyed = true;
        if self.selected.as_ref() == Some(&id) {
            return Vec::new();
        }
        self.selected = Some(id);
        vec![Do::Cue(crate::app::cue::SELECT)]
    }

    /// Chooses the clip `id`, by the keys or not: the keys' choice
    /// carries its card's lens; the pointer choosing another card does not, and the
    /// pointer acting on the card chosen leaves it as it was.
    pub fn choose(&mut self, id: &str, keys: bool) {
        if keys {
            self.keyed = true;
        } else if self.selected.as_deref() != Some(id) {
            self.keyed = false;
        }
        self.selected = Some(id.to_owned());
    }

    /// Opens a clip in the player, growing from its card at `from`.
    pub fn open(&mut self, id: &str, from: Rect, keyboard: bool, now: Timestamp) -> Vec<Do> {
        if self.index.get(id).is_none() {
            return Vec::new();
        }
        self.choose(id, keyboard);
        self.picked.clear();
        self.field = None;
        self.opened = Some(Opened {
            id: id.to_owned(),
            at: now,
            from,
            keyboard,
            closing: None,
        });
        vec![Do::Cue(crate::app::cue::CONFIRM)]
    }

    /// The clip open over the library: none once it is on its way out, when the library
    /// takes the hand and the keys again though the picture has not quite gone.
    pub fn showing(&self) -> Option<&Opened> {
        self.opened.as_ref().filter(|o| o.closing.is_none())
    }

    /// Closes the player, back into its card.
    pub fn close(&mut self, now: Timestamp) -> Vec<Do> {
        let Some(opened) = self.opened.as_mut() else {
            return Vec::new();
        };
        if opened.closing.is_none() {
            opened.closing = Some(now);
            self.field = None;
        }
        Vec::new()
    }

    /// Drops motion that has finished by `now`, given how long each kind lasts.
    pub fn settle(
        &mut self,
        now: Timestamp,
        glide: std::time::Duration,
        close: std::time::Duration,
        land: std::time::Duration,
        undo: std::time::Duration,
    ) {
        self.glides
            .retain(|_, g| now.saturating_since(g.at) < glide);
        self.heading_glides
            .retain(|_, g| now.saturating_since(g.at) < glide);
        self.arrivals
            .retain(|_, at| now.saturating_since(*at) < land);
        self.collapses
            .retain(|c| now.saturating_since(c.at) < glide);
        if self
            .toast
            .as_ref()
            .is_some_and(|t| now.saturating_since(t.at) >= undo)
        {
            self.toast = None;
        }
        if self
            .opened
            .as_ref()
            .and_then(|o| o.closing)
            .is_some_and(|at| now.saturating_since(at) >= close)
        {
            self.opened = None;
        }
    }

    /// Whether anything is still moving at `now`.
    pub fn animating(&self) -> bool {
        !self.glides.is_empty()
            || !self.heading_glides.is_empty()
            || !self.arrivals.is_empty()
            || !self.collapses.is_empty()
            || self.toast.is_some()
            || self.opened.as_ref().is_some_and(|o| o.closing.is_some())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use glint_core::library::Entry;

    fn at(ms: u64) -> Timestamp {
        Timestamp::from_nanos(ms * 1_000_000)
    }

    fn entry(id: &str, unix_ms: i64, day: &str) -> Entry {
        Entry {
            id: id.into(),
            game: id.split('/').nth(1).unwrap_or("").into(),
            started_unix_ms: unix_ms,
            started_local: format!("{day}T10:00:00"),
            thumbnail: Some(format!("{id}.thumb.png")),
            ..Entry::default()
        }
    }

    fn clips() -> Clips {
        let mut index = Index::new("root");
        index.entries = vec![
            entry("Clips/Roblox/a.mp4", 1, "2026-12-05"),
            entry("Clips/Roblox/b.mp4", 3, "2026-12-06"),
            entry("Clips/Halo/c.mp4", 2, "2026-12-06"),
        ];
        let mut clips = Clips::new(Some(index));
        clips.index.sort();
        clips.today = ("2026-12-06".into(), "2026-12-05".into());
        clips
    }

    #[test]
    fn the_cache_paints_first_and_the_service_s_revision_asks_once() {
        let mut c = clips();
        assert_eq!(c.order().len(), 3);
        assert!(!c.fresh);
        assert_eq!(c.revision(4), [Do::Ask(Request::Library)]);
        assert!(c.revision(4).is_empty());
        // The first answer is not an arrival (it replaces the cache); later new
        // clips are.
        let mut index = c.index.clone();
        c.take_index(index.clone(), at(10), &[]);
        assert!(c.arrivals.is_empty());
        index
            .entries
            .push(entry("Clips/Roblox/d.mp4", 9, "2026-12-06"));
        c.take_index(
            index,
            at(20),
            &[("Clips/Roblox/b.mp4".into(), Rect::new(0.0, 0.0, 1.0, 1.0))],
        );
        assert!(c.arrivals.contains_key("Clips/Roblox/d.mp4"));
        assert!(c.glides.contains_key("Clips/Roblox/b.mp4"));
    }

    #[test]
    fn a_delete_collapses_offers_undo_and_undo_puts_it_back_selected() {
        let mut c = clips();
        let card = ("Clips/Roblox/b.mp4".into(), Rect::new(0.0, 0.0, 10.0, 10.0));
        let cmds = c.delete("Clips/Roblox/b.mp4", &[card], at(5));
        assert!(cmds.contains(&Do::Ask(Request::DeleteClip("Clips/Roblox/b.mp4".into()))));
        assert_eq!(c.order().len(), 2);
        assert_eq!(c.collapses.len(), 1);
        // An index from the service meanwhile still has it: it stays out.
        let mut stale = c.index.clone();
        stale
            .entries
            .push(entry("Clips/Roblox/b.mp4", 3, "2026-12-06"));
        c.take_index(stale, at(6), &[]);
        assert!(c.entry("Clips/Roblox/b.mp4").is_none());
        let cmds = c.undo();
        assert!(cmds.contains(&Do::Ask(Request::UndoDelete("Clips/Roblox/b.mp4".into()))));
        assert!(c.entry("Clips/Roblox/b.mp4").is_some());
        assert_eq!(c.selected.as_deref(), Some("Clips/Roblox/b.mp4"));
        assert!(c.toast.is_none() && c.collapses.is_empty());
    }

    #[test]
    fn several_are_picked_one_by_one_through_and_all() {
        let (a, b, halo) = (
            "Clips/Roblox/a.mp4",
            "Clips/Roblox/b.mp4",
            "Clips/Halo/c.mp4",
        );
        let mut c = clips();
        let shown: Vec<ClipId> = (c.order().into_iter())
            .map(|i| c.index.entries[i].id.clone())
            .collect();
        c.choose(a, false);
        c.pick(b, false);
        assert_eq!(c.picked, [a, b].map(String::from).into());
        assert_eq!(c.selected.as_deref(), Some(b));
        c.pick(b, false);
        assert_eq!(c.picked, [a].map(String::from).into());
        assert_eq!(c.selected.as_deref(), Some(a));
        // Through: from the one selected, either way, and from it again.
        c.choose(&shown[1], false);
        c.pick(&shown[2], true);
        assert_eq!(c.picked, shown[1..].iter().cloned().collect());
        c.pick(&shown[0], true);
        assert_eq!(c.picked, shown[..2].iter().cloned().collect());
        assert_eq!(c.selected.as_ref(), Some(&shown[1]));
        c.pick_all();
        assert_eq!(c.acting(halo), shown, "in the order shown");
        // Another card's act is its own.
        c.pick(halo, false);
        assert_eq!(c.acting(halo), [halo]);
        // One the service no longer has is picked no more.
        let mut index = c.index.clone();
        index.entries.retain(|e| e.id != a);
        c.take_index(index, at(1), &[]);
        assert_eq!(c.picked, [b].map(String::from).into());
    }

    #[test]
    fn what_acts_on_one_picked_acts_on_all_with_one_cue() {
        let mut c = clips();
        let cues = |dos: &[Do]| dos.iter().filter(|d| matches!(d, Do::Cue(_))).count();
        c.index.entries[0].favorite = true;
        c.index.entries[1].tags = vec!["old".into()];
        c.pick_all();
        let all = c.acting("Clips/Roblox/a.mp4");
        let dos = c.toggle_star(&all[0]);
        assert_eq!((dos.len(), cues(&dos)), (4, 1));
        assert!(c.index.entries.iter().all(|e| e.favorite));
        c.toggle_star(&all[0]);
        assert!(c.index.entries.iter().all(|e| !e.favorite));
        c.type_in(Field::Tag);
        c.typed("clutch");
        let dos = c.commit();
        assert_eq!((dos.len(), cues(&dos)), (4, 1));
        let tagged = |e: &Entry| e.tags.contains(&"clutch".into());
        assert!(c.index.entries.iter().all(tagged));
        let old = |e: &&Entry| e.tags.contains(&"old".into());
        assert_eq!(c.index.entries.iter().filter(old).count(), 1);

        let before = c.index.entries.clone();
        let dos = c.delete(&all[1], &[], at(5));
        assert_eq!((dos.len(), cues(&dos)), (4, 1));
        assert!(c.index.entries.is_empty() && c.picked.is_empty());
        let mut stale = c.index.clone();
        stale.entries.clone_from(&before);
        c.take_index(stale, at(6), &[]);
        assert!(c.index.entries.is_empty(), "all of them stay out");
        let dos = c.undo();
        assert_eq!((dos.len(), cues(&dos)), (4, 1));
        assert_eq!(c.index.entries, before);
        assert_eq!(c.acting(&all[0]), all, "picked again");
    }

    #[test]
    fn the_toast_leaves_when_its_time_is_over() {
        let mut c = clips();
        c.delete("Clips/Roblox/a.mp4", &[], at(0));
        let undo = std::time::Duration::from_secs(6);
        let glide = std::time::Duration::from_millis(250);
        c.settle(at(5_999), glide, glide, glide, undo);
        assert!(c.toast.is_some());
        c.settle(at(6_000), glide, glide, glide, undo);
        assert!(c.toast.is_none());
        assert!(c.undo().is_empty(), "nothing to take back");
    }

    #[test]
    fn search_filters_as_typed_and_escape_clears_it() {
        let mut c = clips();
        c.type_in(Field::Search);
        c.typed("hal");
        assert_eq!(c.order().len(), 1);
        c.backspace();
        c.backspace();
        c.backspace();
        assert_eq!(c.order().len(), 3);
        c.typed("roblox\n");
        assert_eq!(c.query.text, "roblox", "control characters are dropped");
        assert_eq!(c.order().len(), 2);
        c.cancel();
        assert!(c.query.text.is_empty());
        assert_eq!(c.order().len(), 3);
    }

    #[test]
    fn a_title_and_tags_are_kept_tidy_and_sent() {
        let mut c = clips();
        c.open(
            "Clips/Halo/c.mp4",
            Rect::new(0.0, 0.0, 1.0, 1.0),
            false,
            at(0),
        );
        c.type_in(Field::Title);
        c.typed("  big   win ");
        let cmds = c.commit();
        assert!(cmds.contains(&Do::Ask(Request::EditClip {
            id: "Clips/Halo/c.mp4".into(),
            edit: ClipEdit::Title("big win".into()),
        })));
        assert_eq!(c.entry("Clips/Halo/c.mp4").expect("c").title, "big win");
        c.type_in(Field::Tag);
        c.typed("ranked");
        c.commit();
        c.type_in(Field::Tag);
        c.typed("RANKED");
        c.commit();
        assert_eq!(c.entry("Clips/Halo/c.mp4").expect("c").tags, ["ranked"]);
        c.untag("Clips/Halo/c.mp4", 0);
        assert!(c.entry("Clips/Halo/c.mp4").expect("c").tags.is_empty());
    }

    /// Up and Down go to the row above or below as it is laid out, a game's cards
    /// starting a row of their own: 7 clips of one game and 3 of the next, 5 across,
    /// are rows of 5, 2 and 3.
    #[test]
    fn up_and_down_go_a_row_at_a_time_across_games() {
        let lens = [7, 3];
        let go = |at, way| stepped(&lens, 5, at, way);
        assert_eq!(go(1, Way::Down), 6, "the same column of the short row");
        assert_eq!(go(3, Way::Down), 6, "its last card, not the next game's");
        assert_eq!(go(6, Way::Down), 8, "the next game's second");
        assert_eq!(go(8, Way::Up), 6);
        assert_eq!(go(9, Way::Up), 6);
        assert_eq!(go(5, Way::Up), 0);
        // Nowhere to go: it stays.
        assert_eq!((go(2, Way::Up), go(9, Way::Down)), (2, 9));
        assert_eq!((go(0, Way::Left), go(9, Way::Right)), (0, 9));
        assert_eq!((go(7, Way::Left), go(6, Way::Right)), (6, 7));
        // One grid, not grouped, and nothing at all.
        assert_eq!(stepped(&[12], 5, 4, Way::Down), 9);
        assert_eq!(stepped(&[12], 5, 9, Way::Down), 11);
        assert_eq!(stepped(&[], 5, 0, Way::Down), 0);
    }

    /// A clip deleted with the keys leaves its place: the next arrow goes on from
    /// there, to its neighbour that way, not to the top. Nothing is chosen
    /// meanwhile, so a second Delete does nothing.
    #[test]
    fn the_arrows_go_on_from_where_a_deleted_clip_was() {
        let ids = ["b", "a", "c"].map(|n| match n {
            "c" => "Clips/Halo/c.mp4".to_owned(),
            n => format!("Clips/Roblox/{n}.mp4"),
        });
        for (way, lands) in [
            (Way::Right, 2),
            (Way::Down, 2),
            (Way::Left, 0),
            (Way::Up, 0),
        ] {
            let mut c = clips();
            c.choose(&ids[1], true);
            c.delete(&ids[1], &[], at(0));
            assert_eq!(c.selected, None);
            c.select_toward(way, 5);
            assert_eq!(c.selected.as_ref(), Some(&ids[lands]), "{way:?}");
        }
        // The last one gone: the one before it, either way.
        let mut c = clips();
        c.choose(&ids[2], true);
        c.delete(&ids[2], &[], at(0));
        c.select_toward(Way::Right, 5);
        assert_eq!(c.selected.as_ref(), Some(&ids[1]));
    }

    #[test]
    fn stars_filters_and_arrows_move_in_reading_order() {
        let mut c = clips();
        c.toggle_star("Clips/Halo/c.mp4");
        c.toggle_starred();
        assert_eq!(c.order().len(), 1);
        c.toggle_starred();
        // Roblox first (its newest clip is newest), today before yesterday.
        let next = |c: &mut Clips| c.select_toward(Way::Right, 5);
        next(&mut c);
        assert_eq!(c.selected.as_deref(), Some("Clips/Roblox/b.mp4"));
        next(&mut c);
        assert_eq!(c.selected.as_deref(), Some("Clips/Roblox/a.mp4"));
        next(&mut c);
        assert_eq!(c.selected.as_deref(), Some("Clips/Halo/c.mp4"));
        assert!(next(&mut c).is_empty(), "the end");
        c.show_kind(Kind::Export);
        assert!(c.order().is_empty());
    }

    #[test]
    fn past_the_most_kept_the_thumbnails_longest_off_screen_go() {
        let mut c = Clips::new(Some(Index::new("root")));
        let n = THUMBS_KEPT + 10;
        c.index.entries = (0..n)
            .map(|i| entry(&format!("Clips/Game/{i:03}.mp4"), i as i64, "2026-12-06"))
            .collect();
        let picture = Picture {
            key: 1,
            width: 1,
            height: 1,
            bgra: Arc::from([0u8; 4]),
        };
        let path = |c: &Clips, i: usize| c.index.entries[i].thumbnail.clone().expect("a path");
        // Scrolled down a screen of 8 at a time, each read as it comes.
        for screen in (0..n).collect::<Vec<_>>().chunks(8) {
            for want in c.want_thumbs(screen) {
                let Do::Thumb(p) = want else { continue };
                c.take_thumb(p, Some(picture.clone()));
            }
        }
        let read = c.thumbs.values().filter(|p| p.is_some()).count();
        assert_eq!(read, THUMBS_KEPT, "no more than the most kept");
        assert!(
            !c.thumbs.contains_key(&path(&c, 0)),
            "the first screen went"
        );
        assert!(
            c.thumbs.contains_key(&path(&c, n - 1)),
            "the last screen stays"
        );
        // Back to the top while the first is still being read: the screen is read
        // again, and the longest gone make room, never the one still being read
        // (its answer would be lost).
        c.thumbs.insert(path(&c, 0), None);
        let top: Vec<usize> = (1..=12).collect();
        for want in c.want_thumbs(&top) {
            let Do::Thumb(p) = want else { continue };
            c.take_thumb(p, Some(picture.clone()));
        }
        let _ = c.want_thumbs(&top);
        let read = c.thumbs.values().filter(|p| p.is_some()).count();
        assert_eq!(read, THUMBS_KEPT);
        assert_eq!(c.thumbs.get(&path(&c, 0)), Some(&None));
        assert!(
            top.iter()
                .all(|&i| c.thumbs.get(&path(&c, i)).is_some_and(Option::is_some))
        );
        // The second screen went in its turn: asked for again when it comes back.
        assert!(!c.want_thumbs(&[13]).is_empty());
    }

    #[test]
    fn thumbnails_are_asked_for_once_and_scroll_stays_in_range() {
        let mut c = clips();
        assert_eq!(c.want_thumbs(&[0, 1]).len(), 2);
        assert!(c.want_thumbs(&[0, 1]).is_empty());
        c.scroll_by(5_000.0, 600.0, 1_000.0);
        assert!(
            (c.scroll - 540.0).abs() < 1e-9,
            "a wheel moves at most 90% of a view"
        );
        c.scroll_by(5_000.0, 600.0, 1_000.0);
        assert!((c.scroll - 1_000.0).abs() < 1e-9);
        c.scroll_by(-5_000.0, 600.0, 1_000.0);
        c.scroll_by(-5_000.0, 600.0, 1_000.0);
        assert!(c.scroll.abs() < 1e-9);
    }
}
