//! One question reaches everything. Ctrl+K turns the Island into a
//! search over every place: the tabs, System's pages and every setting on them,
//! Studio's sources and the clips. What is typed finds them, best first; Up and
//! Down choose, the choice a drop of glass that glides between them; Enter goes
//! there. Nothing is described: each is found by the name it already has, with its
//! glyph, and a setting by its page's glyph too. Decisions only: the time comes in
//! as `now`, and what is searched comes in gathered.

use glint_core::clock::Timestamp;
use glint_core::library::ClipId;
use glint_core::tokens::Tokens;
use glint_ui::icons::Icon;
use glint_ui::pill::Pill;

use crate::app::Tab;
use crate::reveal::Reveal;
use crate::system::Page;

/// Where a found thing is.
#[derive(Clone, Debug, PartialEq)]
pub enum Goal {
    /// A tab.
    Tab(Tab),
    /// A settings page.
    Page(Page),
    /// A setting, by its row's name on its page.
    Setting {
        /// Its page.
        page: Page,
        /// Its row's name.
        name: String,
    },
    /// A clip in the library.
    Clip(ClipId),
    /// A source in Studio's shown scene, by its place in the list.
    Source(usize),
}

/// One thing the search can find.
#[derive(Clone, Debug, PartialEq)]
pub struct Entry {
    /// Where it is.
    pub goal: Goal,
    /// Its glyph.
    pub icon: Icon,
    /// Its name, as it is shown where it is.
    pub name: String,
    /// What else finds it, not shown (a clip's game).
    pub also: String,
    /// The glyph of the place it is in, at the row's right, where its name alone
    /// could be in more than one place (a setting's page).
    pub place: Option<Icon>,
    /// A clip's picture, by its thumbnail's path: shown in place of the glyph
    /// once read, so clips with the same name are told apart by what they hold.
    pub thumb: Option<String>,
}

impl Entry {
    /// `name`, at `goal`, with `icon`; nothing else finds it.
    pub fn new(goal: Goal, icon: Icon, name: &str) -> Self {
        Entry {
            goal,
            icon,
            name: name.to_owned(),
            also: String::new(),
            place: None,
            thumb: None,
        }
    }
}

/// How well `query` names `name`, higher better; `None` if it does not. Case is
/// ignored. A run of the query inside the name beats letters scattered through
/// it; at the start of a word beats inside one; nearer the start and in a shorter
/// name beats further and longer. Scattered letters come in order, each at a
/// word's start or right after the one before ("ki" finds "Keyframe interval";
/// letters strewn inside words find nothing); spaces in the query are skipped.
pub fn score(query: &str, name: &str) -> Option<i64> {
    let q: String = query.trim().to_lowercase();
    if q.is_empty() {
        return Some(0);
    }
    let n: Vec<char> = name.to_lowercase().chars().collect();
    let qc: Vec<char> = q.chars().collect();
    let starts = |i: usize| i == 0 || !n[i - 1].is_alphanumeric();
    let short = n.len() as i64 / 8;
    // A run: wherever it starts, the best of them.
    let runs = (0..n.len())
        .filter(|&i| n[i..].starts_with(&qc))
        .map(|i| 1000 + if starts(i) { 500 } else { 0 } - i as i64 - short)
        .max();
    if runs.is_some() {
        return runs;
    }
    // Scattered: each letter at a word's start or after the one before.
    let mut total = 0;
    let mut from = 0;
    let mut last: Option<usize> = None;
    for c in qc.into_iter().filter(|c| !c.is_whitespace()) {
        let next = |i: usize| last.is_some_and(|l| l + 1 == i);
        let i = (from..n.len()).find(|&i| n[i] == c && (starts(i) || next(i)))?;
        total += if next(i) { 5 } else { 8 };
        last = Some(i);
        from = i + 1;
    }
    Some(total - short)
}

/// The entries `query` finds, best first, at most `most`: by name, or a little
/// less well by what else finds them. Equal ones keep the entries' order (places,
/// pages, settings, sources, clips; on System its pages and settings first).
/// An empty query finds the first `most`.
pub fn find(entries: &[Entry], query: &str, most: usize) -> Vec<usize> {
    let mut found: Vec<(i64, usize)> = entries
        .iter()
        .enumerate()
        .filter_map(|(i, e)| {
            let by_name = score(query, &e.name);
            let by_also = (!e.also.is_empty())
                .then(|| score(query, &e.also).map(|s| s - 10))
                .flatten();
            by_name.max(by_also).map(|s| (s, i))
        })
        .collect();
    found.sort_by(|a, b| b.0.cmp(&a.0).then(a.1.cmp(&b.1)));
    found.into_iter().take(most).map(|(_, i)| i).collect()
}

/// The Island as a search.
#[derive(Clone, Debug, Default)]
pub struct Palette {
    /// Open: it takes the keys.
    pub open: bool,
    /// How open it is, on its spring.
    size: Reveal,
    /// What is typed.
    pub query: String,
    /// It shows chosen: the next key replaces it.
    pub fresh: bool,
    /// Everything it can find, gathered as it opened.
    pub entries: Vec<Entry>,
    /// What the query finds, best first (indices into `entries`).
    pub hits: Vec<usize>,
    /// The chosen hit.
    pub at: usize,
    /// The chosen hit's drop.
    pub pill: Pill,
}

impl Palette {
    /// How open it is at `now`: 0 the Island, 1 the search.
    pub fn openness(&self, now: Timestamp) -> f64 {
        self.size.value(self.open, now)
    }

    /// Opens it over `entries` with nothing typed, from wherever its size is.
    /// With reduced motion the view fades it in place on the same spring.
    pub fn open(&mut self, entries: Vec<Entry>, now: Timestamp, tokens: &Tokens) {
        self.entries = entries;
        self.query.clear();
        self.fresh = false;
        self.refind(tokens);
        self.pill = Pill::default();
        self.resize(true, now, tokens);
    }

    /// Closes it, from wherever its size is; what it found stays drawn as it goes.
    pub fn close(&mut self, now: Timestamp, tokens: &Tokens) {
        self.resize(false, now, tokens);
    }

    fn resize(&mut self, open: bool, now: Timestamp, tokens: &Tokens) {
        if self.open == open {
            return;
        }
        self.open = open;
        // Even with reduced motion: the view fades it in place on this spring.
        let spring = tokens.island.search.spring;
        self.size.go(open, now, spring, tokens, false);
    }

    /// What is typed changed: it finds again, the best chosen.
    pub fn refind(&mut self, tokens: &Tokens) {
        self.hits = find(&self.entries, &self.query, tokens.island.search.rows);
        self.at = 0;
        self.pill.stop();
    }

    /// Text typed: it finds again.
    pub fn typed(&mut self, text: &str, tokens: &Tokens) {
        if crate::typed::put(&mut self.query, &mut self.fresh, text) {
            self.refind(tokens);
        }
    }

    /// Backspace: the last letter goes, and it finds again.
    pub fn backspace(&mut self, tokens: &Tokens) {
        if !self.query.is_empty() {
            crate::typed::back(&mut self.query, &mut self.fresh);
            self.refind(tokens);
        }
    }

    /// Chooses the hit `to`, the drop gliding there on the constant tier's spring
    /// (a selection).
    pub fn choose(&mut self, to: usize, now: Timestamp, tokens: &Tokens, reduced: bool) {
        if to >= self.hits.len() || to == self.at {
            return;
        }
        let from = self.pill.span(self.at as f64, now, tokens).1;
        self.pill.go(
            from,
            to as f64,
            now,
            tokens.motion.liquid.segment,
            tokens,
            reduced,
        );
        self.at = to;
    }

    /// The hit after (or before) the chosen one; it stops at the ends.
    pub fn step(&mut self, down: bool, now: Timestamp, tokens: &Tokens, reduced: bool) {
        let to = if down {
            (self.at + 1).min(self.hits.len().saturating_sub(1))
        } else {
            self.at.saturating_sub(1)
        };
        self.choose(to, now, tokens, reduced);
    }

    /// The chosen hit's entry.
    pub fn chosen(&self) -> Option<&Entry> {
        self.hits.get(self.at).and_then(|&i| self.entries.get(i))
    }

    /// Whether anything of it moves at `now`.
    pub fn moving(&self, now: Timestamp, tokens: &Tokens) -> bool {
        self.size.moving(now) || self.pill.moving(tokens, now)
    }

    /// Once a frame: what settled rests.
    pub fn tick(&mut self, now: Timestamp, tokens: &Tokens) {
        self.size.tick(now);
        self.pill.tick(tokens, now);
    }
}

#[cfg(test)]
mod tests {
    use super::{Entry, Goal, Palette, find, score};
    use crate::app::Tab;
    use crate::system::Page;
    use glint_core::clock::Timestamp;
    use glint_core::tokens::Tokens;
    use glint_ui::icons::Icon;

    fn entry(name: &str, also: &str) -> Entry {
        Entry {
            also: also.into(),
            ..Entry::new(Goal::Tab(Tab::Studio), Icon::Studio, name)
        }
    }

    #[test]
    fn a_run_at_a_word_s_start_beats_one_inside_a_word_which_beats_scattered_letters() {
        let word = score("rate", "Frame rate").expect("a word");
        let inside = score("rate", "Separate").expect("inside");
        let scattered = score("rate", "Rare tea").expect("scattered");
        assert!(
            word > inside && inside > scattered,
            "{word} {inside} {scattered}"
        );
        assert_eq!(score("RATE", "frame RATE"), Some(word), "case is ignored");
        assert_eq!(score("xyz", "Frame rate"), None);
        assert_eq!(score("tare", "Rate"), None, "in order");
        // Nearer the start, and shorter, first.
        assert!(score("bit", "Bitrate") > score("bit", "Audio bitrate"));
        // Scattered: each at a word's start or after the one before.
        assert!(score("ki", "Keyframe interval").is_some());
        assert!(score("bit rate", "Bitrate").is_some(), "spaces skipped");
        assert_eq!(score("rate", "Retargeted"), None, "strewn inside words");
        assert_eq!(score("kf", "Keyframe interval"), None);
        assert_eq!(score("  ", "anything"), Some(0));
    }

    #[test]
    fn it_finds_by_name_then_by_what_else_names_it_best_first() {
        let entries = [
            entry("Today · 10:00 AM", "Roblox"),
            entry("Bitrate", ""),
            entry("Roblox", ""),
            entry("Audio bitrate", ""),
        ];
        assert_eq!(find(&entries, "bitrate", 7), [1, 3]);
        // By name first, by its game a little less well.
        assert_eq!(find(&entries, "roblox", 7), [2, 0]);
        assert_eq!(find(&entries, "", 2), [0, 1], "empty: the first");
        assert!(find(&entries, "qqq", 7).is_empty());
    }

    #[test]
    fn typing_finds_again_and_the_choice_glides_and_stops_at_the_ends() {
        let tokens = Tokens::builtin();
        let at = |ms: u64| Timestamp::from_nanos(ms * 1_000_000);
        let entries = vec![
            Entry {
                goal: Goal::Page(Page::Encoder),
                ..entry("Encoder", "")
            },
            entry("Bitrate", ""),
            entry("Audio bitrate", ""),
        ];
        let mut p = Palette::default();
        p.open(entries, at(0), &tokens);
        assert!(p.open && p.moving(at(1), &tokens));
        assert_eq!(p.hits, [0, 1, 2]);
        p.typed("bit", &tokens);
        assert_eq!(p.hits, [1, 2]);
        p.step(true, at(10), &tokens, false);
        assert_eq!(p.chosen().map(|e| e.name.as_str()), Some("Audio bitrate"));
        p.step(true, at(20), &tokens, false);
        assert_eq!(p.at, 1, "stops at the end");
        p.backspace(&tokens);
        p.backspace(&tokens);
        p.backspace(&tokens);
        assert_eq!(
            (p.query.as_str(), p.at),
            ("", 0),
            "found again, the best chosen"
        );
        p.typed("enc", &tokens);
        assert_eq!(
            p.chosen().map(|e| &e.goal),
            Some(&Goal::Page(Page::Encoder))
        );
        p.close(at(30), &tokens);
        assert!(!p.open);
        assert!(p.openness(at(31)) > 0.0, "it goes, not at once");
    }
}
