//! The Island as a search (one question reaches everything): what it
//! gathers, the keys it takes, and going where the chosen find is. Pure.

use glint_core::clock::Timestamp;
use glint_core::tokens::Tokens;
use glint_ui::icons::Icon;

use super::{App, Cmd, GlintKind, Key, Mods, Tab, cue};
use crate::coast::Scroller;
use crate::palette::{Entry, Goal};
use crate::system::Page;
use crate::view::{Layout, Target};

impl App {
    /// Everything the search can find, in the order equal finds keep: the places,
    /// System's pages, every setting on them, Studio's sources, the clips.
    fn searchable(&mut self, layout: &Layout, tokens: &Tokens) -> Vec<Entry> {
        let mut out: Vec<Entry> = Tab::ALL
            .iter()
            .map(|&tab| {
                let (icon, word) = crate::chrome::face(tab);
                Entry::new(Goal::Tab(tab), icon, word)
            })
            .collect();
        out.extend(
            Page::ALL
                .iter()
                .map(|&page| Entry::new(Goal::Page(page), page.icon(), page.name())),
        );
        // Each page's rows as it lays them out, so a setting is found by the name
        // it is shown with; the page shown is put back.
        let places = Tab::ALL.len();
        let shown = self.system.page;
        let content = layout.chrome.content;
        for page in Page::ALL {
            self.system.page = page;
            let rows = crate::system_view::layout(self, content, tokens).rows;
            for row in rows {
                let name = row.name.trim();
                if name.is_empty()
                    || out.iter().any(|e| {
                        matches!(&e.goal, Goal::Setting { page: p, name: n } if *p == page && n == name)
                    })
                {
                    continue;
                }
                // Its page's glyph at the right only where its own is at the left.
                out.push(Entry {
                    place: row.icon.filter(|i| *i != page.icon()).map(|_| page.icon()),
                    ..Entry::new(
                        Goal::Setting {
                            page,
                            name: name.to_owned(),
                        },
                        row.icon.unwrap_or(page.icon()),
                        name,
                    )
                });
            }
        }
        self.system.page = shown;
        // Asked on System, its own pages and settings come first, so a tie goes
        // to them.
        if self.tab == Tab::System {
            let system = out.len();
            out[..system].rotate_left(places);
        }
        for (i, source) in self.studio.profile.sources().iter().enumerate() {
            let (icon, name) = crate::studio_view::source_face(self, source);
            out.push(Entry {
                place: Some(Icon::Studio),
                ..Entry::new(Goal::Source(i), icon, &name)
            });
        }
        let (today, yesterday) = (&self.clips.today.0, &self.clips.today.1);
        for e in &self.clips.index.entries {
            let name = if e.has_title() {
                e.title.clone()
            } else {
                crate::clips_view::when(&e.started_local, today, yesterday)
            };
            // Found by its game's own name and the one it is shown by.
            let mut also = e.game.clone();
            let shown = self.games.name(&e.game, &e.exe);
            if shown != e.game {
                also.push(' ');
                also.push_str(shown);
            }
            for tag in &e.tags {
                also.push(' ');
                also.push_str(tag);
            }
            out.push(Entry {
                also,
                thumb: e.thumbnail.clone(),
                ..Entry::new(Goal::Clip(e.id.clone()), Icon::Clips, &name)
            });
        }
        out
    }

    /// Ctrl+K: the Island becomes the search, with nothing typed. A menu or a
    /// popover closes, and what was typed is kept; the Island, if open, gives way to
    /// it.
    pub(super) fn open_search(
        &mut self,
        now: Timestamp,
        tokens: &Tokens,
        layout: &Layout,
    ) -> Vec<Cmd> {
        let mut out = self.keep_typed(now);
        let entries = self.searchable(layout, tokens);
        self.menu = None;
        self.popover = None;
        self.island.set_open(false, now, tokens, true);
        self.island.held = false;
        self.palette.open(entries, now, tokens);
        out.push(Cmd::Cue(cue::SELECT));
        out
    }

    /// The keys while the search is open: it takes them all. Up and Down (and Tab)
    /// choose, Enter goes, Escape or Ctrl+K again closes, Backspace unwrites.
    pub(super) fn search_key(
        &mut self,
        key: Key,
        mods: Mods,
        now: Timestamp,
        tokens: &Tokens,
        layout: &Layout,
    ) -> Vec<Cmd> {
        let reduced = self.reduced;
        match key {
            Key::Escape => self.palette.close(now, tokens),
            Key::Letter('K') if mods.ctrl => self.palette.close(now, tokens),
            Key::Up => self.palette.step(false, now, tokens, reduced),
            Key::Down => self.palette.step(true, now, tokens, reduced),
            Key::Tab => self.palette.step(!mods.shift, now, tokens, reduced),
            Key::Backspace => self.palette.backspace(tokens),
            Key::Enter => return self.search_go(now, tokens, layout),
            _ => {}
        }
        Vec::new()
    }

    /// Text typed while the search is open: it finds again.
    pub(super) fn search_typed(&mut self, text: &str, tokens: &Tokens) -> bool {
        if !self.palette.open {
            return false;
        }
        self.palette.typed(text, tokens);
        true
    }

    /// The pointer over find `i` chooses it.
    pub(super) fn search_pointer(&mut self, now: Timestamp, tokens: &Tokens) {
        if let Target::Hit(i) = self.hover {
            self.palette.choose(i, now, tokens, self.reduced);
        }
    }

    /// Find `i` clicked: it is chosen and gone to.
    pub(super) fn search_pressed(
        &mut self,
        i: usize,
        now: Timestamp,
        tokens: &Tokens,
        layout: &Layout,
    ) -> Vec<Cmd> {
        self.palette.choose(i, now, tokens, self.reduced);
        self.search_go(now, tokens, layout)
    }

    /// Goes where the chosen find is, and the search closes into the Island: a
    /// place is shown; a page too; a setting's page, scrolled to it, the keyboard
    /// on it; a source selected, with its glint pass; a clip selected in the
    /// library, scrolled to, with its glint pass (anything hiding it put aside).
    fn search_go(&mut self, now: Timestamp, tokens: &Tokens, layout: &Layout) -> Vec<Cmd> {
        let Some((goal, name)) = self
            .palette
            .chosen()
            .map(|e| (e.goal.clone(), e.name.clone()))
        else {
            return Vec::new();
        };
        let reduced = self.reduced;
        self.palette.close(now, tokens);
        let mut out = Vec::new();
        let tab = match &goal {
            Goal::Tab(tab) => *tab,
            Goal::Page(_) | Goal::Setting { .. } => Tab::System,
            Goal::Source(_) => Tab::Studio,
            Goal::Clip(_) => Tab::Clips,
        };
        // A source was found in the layout Studio is on: it opens on that one.
        let stays = self.stays.take_if(|_| matches!(goal, Goal::Source(_)));
        out.extend(self.switch(tab, true, now, tokens));
        self.stays = self.stays.take().or(stays);
        // What went while the search was open is not gone to, nor what took its place.
        let there = match &goal {
            Goal::Source(i) => (self.studio.profile.sources().get(*i))
                .is_some_and(|s| crate::studio_view::source_face(self, s).1 == name),
            Goal::Clip(id) => self.clips.index.get(id).is_some(),
            Goal::Tab(_) | Goal::Page(_) | Goal::Setting { .. } => true,
        };
        if !there {
            if out.is_empty() {
                out.push(Cmd::Cue(cue::FAILED));
            }
            return out;
        }
        match goal {
            Goal::Tab(_) => {}
            Goal::Page(page) => {
                out.extend(self.system_page(page, now, tokens, true));
                self.focus = Some(Target::Page(page));
            }
            Goal::Setting { page, name } => {
                out.extend(self.system_page(page, now, tokens, true));
                self.search_show_setting(&name, layout.size, tokens);
            }
            Goal::Source(i) => {
                if self.studio.selected != Some(i) {
                    self.studio.selected = Some(i);
                    self.glint.trigger(now, GlintKind::Selection, reduced);
                }
            }
            Goal::Clip(id) => {
                let clips = &mut self.clips;
                if clips.opened.is_some() {
                    out.extend(self.close_clip(now));
                }
                let clips = &mut self.clips;
                if let Some(entry) = clips.index.get(&id)
                    && !clips.query.matches(entry)
                {
                    clips.query.kind = entry.kind;
                    clips.query.favorites = false;
                    clips.query.text.clear();
                }
                clips.choose(&id, true);
                clips.lensed = None;
                self.glint.trigger(now, GlintKind::Selection, reduced);
                self.clips_show_selected(layout.size, tokens, None);
            }
        }
        if out.is_empty() {
            out.push(Cmd::Cue(cue::SELECT));
        }
        out
    }

    /// Scrolls the page shown to the setting named `name` and puts the keyboard on
    /// its first control, laid out in a window `size` big.
    fn search_show_setting(&mut self, name: &str, size: (f64, f64), tokens: &Tokens) {
        let l = Layout::new(self, size, tokens);
        let Some(row) = l.system.rows.iter().find(|r| r.name.trim() == name) else {
            return;
        };
        let r = row.rect;
        let control = l.order.iter().find(|(c, t)| {
            !crate::system_view::pinned(*t)
                && c.y + c.h / 2.0 >= r.y
                && c.y + c.h / 2.0 <= r.y + r.h
        });
        self.focus = control.map(|(_, t)| *t);
        let band = super::system::kept_clear(&l, tokens);
        let max = l.system.max_scroll();
        self.bring_into_view(Scroller::System, r, band, max, tokens, None);
    }

    /// Scrolls Clips' list so the selected card shows whole below its game's name,
    /// laid out in a window `size` big; it does not move if it already does. Moved
    /// by the keys (`glide` at that time), it glides there.
    pub(super) fn clips_show_selected(
        &mut self,
        size: (f64, f64),
        tokens: &Tokens,
        glide: Option<Timestamp>,
    ) {
        let l = Layout::new(self, size, tokens);
        if let Some(r) = l.clips.chosen {
            let (band, max) = (l.clips.clear, l.clips.max_scroll());
            self.bring_into_view(Scroller::Clips, r, band, max, tokens, glide);
        }
    }
}
