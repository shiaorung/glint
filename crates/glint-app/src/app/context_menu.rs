//! Right-click menus on the app: what the pointer is on, chosen
//! as a press would choose it, and its menu; the menu's keys and choices. Pure:
//! a choice runs the press or the key it names, so it does what that does.

use glint_core::clock::Timestamp;
use glint_core::edits::{Fill, Spot};
use glint_core::tokens::Tokens;
use glint_ui::icons::Icon;
use glint_ui::scene::Rect;
use glint_ui::strings;

use glint_ui::motion::GlintKind;

use super::{App, Cmd, Key, Mods, Tab, cue};
use crate::context::{Context, Does, Entry};
use crate::editor::Tool;
use crate::view::{Layout, Target};

/// What a menu is for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Thing {
    /// A clip's card in the library (an index into its entries).
    Card(usize),
    /// The open clip, on its picture.
    Clip,
    /// A piece on the open clip's timeline.
    Piece(usize),
    /// A title on the open clip's timeline or picture.
    Title(usize),
    /// A source of Studio's scene, on the canvas or in the list.
    Source(usize),
    /// A game in Studio's open chooser (an index into [`App::chooser`]).
    Game(usize),
    /// The editor's Smart Scale: every other shape it can take.
    Scale,
}

/// The shapes Smart Scale's menu offers: the displays there are.
const FILLS: [(Icon, Fill); 5] = [
    (Icon::Wide, Fill::WIDE),
    (Icon::Wide, Fill::Shape(16, 10)),
    (Icon::Classic, Fill::Shape(4, 3)),
    (Icon::Ultrawide, Fill::Shape(21, 9)),
    (Icon::Superwide, Fill::Shape(32, 9)),
];

impl App {
    /// The secondary button came up: the menu of what the pointer is on, at the
    /// pointer. On nothing that has one, nothing opens.
    pub(super) fn right_click(
        &mut self,
        now: Timestamp,
        layout: &Layout,
        tokens: &Tokens,
    ) -> Vec<Cmd> {
        let target = layout.hit(self.pointer.0, self.pointer.1);
        let thing = self.thing_at(target, layout, tokens);
        self.open_menu(thing, self.pointer, false, now)
    }

    /// Shift+F10 or the menu key: the menu of what is selected, over its middle,
    /// with the keyboard on its first entry.
    fn menu_key(&mut self, now: Timestamp, layout: &Layout) -> Vec<Cmd> {
        match self.selected_thing(layout) {
            Some((thing, at)) => self.open_menu(Some(thing), at.center(), true, now),
            None => Vec::new(),
        }
    }

    fn open_menu(
        &mut self,
        thing: Option<Thing>,
        at: (f64, f64),
        keyboard: bool,
        now: Timestamp,
    ) -> Vec<Cmd> {
        // Not while the hand holds something, the search is open or first run asks.
        // A clip full screen has its controls alone.
        let busy = self.pressed.is_some()
            || self.palette.open
            || self.offer.open.is_some()
            || self.first_run.is_some();
        if busy || self.bare() {
            return Vec::new();
        }
        // An open one closes. On nothing with a menu, that is all: what is being
        // typed, or a menu open elsewhere, is left as it was.
        self.context = None;
        let Some(thing) = thing else {
            return Vec::new();
        };
        let entries = self.entries(thing, now);
        if entries.is_empty() {
            return Vec::new();
        }
        // A game's menu opens over the chooser, which stays to show whose it is.
        let chooser = matches!(thing, Thing::Game(_)).then(|| self.popover.clone());
        let mut out = self.close_for_menu(now);
        if let Some(popover) = chooser {
            self.popover = popover;
        }
        self.choose_thing(thing, now);
        let clip = match thing {
            Thing::Card(i) => self.clips.index.entries.get(i).map(|e| e.id.clone()),
            _ => None,
        };
        // It acts on the game it was opened on, whatever the list becomes.
        let offered = match thing {
            Thing::Game(i) => self.chooser().games.into_iter().nth(i).map(|g| g.exe),
            _ => None,
        };
        self.context = Some(Context {
            at,
            entries,
            lit: keyboard.then_some(0),
            clip,
            offered: offered.into_iter().collect(),
        });
        out.push(Cmd::Cue(cue::SELECT));
        out
    }

    /// Whatever else is open closes before a menu opens, what was typed kept, as a
    /// press away does.
    pub(super) fn close_for_menu(&mut self, now: Timestamp) -> Vec<Cmd> {
        let out = self.keep_typed(now);
        self.menu = None;
        self.popover = None;
        if let Some(e) = self.editor.as_mut() {
            e.knob = None;
        }
        out
    }

    /// What `target`, under the pointer, is, for a menu.
    fn thing_at(&self, target: Target, layout: &Layout, tokens: &Tokens) -> Option<Thing> {
        match (self.tab, target) {
            (
                Tab::Clips,
                Target::Card(i)
                | Target::CardStar(i)
                | Target::CardRename(i)
                | Target::CardTag(i)
                | Target::CardShare(i)
                | Target::CardCopy(i)
                | Target::CardReveal(i)
                | Target::CardTrash(i),
            ) if self.clips.showing().is_none() => Some(Thing::Card(i)),
            (Tab::Clips, _) if self.clips.showing().is_some() => {
                self.editor_thing_at(target, layout, tokens)
            }
            (Tab::Studio, Target::Choose(i)) if self.popover == Some(super::Popover::Games) => {
                Some(Thing::Game(i))
            }
            (Tab::Studio, Target::Source(i) | Target::Eye(i)) => Some(Thing::Source(i)),
            (Tab::Studio, Target::Canvas) => {
                let p = layout.to_frame(self.pointer.0, self.pointer.1);
                self.studio
                    .hit(p, Self::reach(layout, tokens))
                    .map(|(i, _)| Thing::Source(i))
            }
            _ => None,
        }
    }

    /// In the open clip: a title, a piece on the filmstrip, or the picture.
    fn editor_thing_at(&self, target: Target, layout: &Layout, tokens: &Tokens) -> Option<Thing> {
        let player = layout.clips.player.as_ref()?;
        let (x, y) = self.pointer;
        let inside = |r: Rect| x >= r.x && x < r.x + r.w && y >= r.y && y < r.y + r.h;
        match target {
            Target::Tool(Tool::Scale) => Some(Thing::Scale),
            Target::TitleBar(i) | Target::TitleBox(i) => Some(Thing::Title(i)),
            Target::Scrub(at) if inside(player.film) => {
                let t = self.timeline_at(at, layout, tokens)?;
                match self.editor.as_ref()?.edits().at(t) {
                    Spot::Piece { index, .. } => Some(Thing::Piece(index)),
                    _ => None,
                }
            }
            _ if inside(player.picture) => Some(Thing::Clip),
            _ => None,
        }
    }

    /// What is selected, for the menu key, and where it is.
    fn selected_thing(&self, layout: &Layout) -> Option<(Thing, Rect)> {
        match self.tab {
            Tab::Clips if self.clips.showing().is_none() => {
                let id = self.clips.selected.as_ref()?;
                let i = self.clips.index.entries.iter().position(|e| &e.id == id)?;
                Some((Thing::Card(i), layout.clips.spot(i)?.rect))
            }
            Tab::Clips => {
                let player = layout.clips.player.as_ref()?;
                if self.focus == Some(Target::Tool(Tool::Scale)) {
                    let mut tools = player.tools.iter();
                    let (_, r) = tools.find(|(tool, _)| *tool == Tool::Scale)?;
                    return Some((Thing::Scale, *r));
                }
                let e = self.editor.as_ref();
                let on_film = |from: u64, to: u64| {
                    let e = e?;
                    let (x0, x1) = (e.x_of(from, player.film), e.x_of(to, player.film));
                    Some(Rect::new(
                        x0,
                        player.film.y,
                        (x1 - x0).max(0.0),
                        player.film.h,
                    ))
                };
                if let Some(i) = e.and_then(crate::editor::Editor::title_selection) {
                    let title = e?.edits().titles.get(i).cloned()?;
                    return Some((Thing::Title(i), on_film(title.from_us, title.to_us)?));
                }
                if let Some(i) = e.and_then(crate::editor::Editor::selection) {
                    let span = *e?.edits().spans().get(i)?;
                    return Some((Thing::Piece(i), on_film(span.start, span.end)?));
                }
                Some((Thing::Clip, player.picture))
            }
            Tab::Studio => {
                let i = self.studio.selected?;
                let layer = self
                    .studio
                    .all_layers()
                    .into_iter()
                    .find(|layer| layer.index == i)?;
                Some((Thing::Source(i), layout.to_screen(layer.drawn())))
            }
            Tab::System => None,
        }
    }

    /// The menu's thing is chosen, as a press on it would choose it, so what the
    /// menu acts on is what is lit.
    fn choose_thing(&mut self, thing: Thing, now: Timestamp) {
        match thing {
            Thing::Card(i) => {
                if let Some(id) = self.clips.index.entries.get(i).map(|e| e.id.clone()) {
                    self.clips.choose(&id, false);
                    // On one of those picked it is for them all; on another, for it.
                    if !self.clips.picked.contains(&id) {
                        self.clips.picked.clear();
                    }
                }
            }
            Thing::Clip | Thing::Game(_) | Thing::Scale => {}
            Thing::Piece(i) => {
                if let Some(e) = self.editor.as_mut() {
                    e.selected = Some(i);
                    e.title = None;
                }
            }
            Thing::Title(i) => {
                if let Some(e) = self.editor.as_mut() {
                    e.title = Some(i);
                    e.selected = None;
                }
            }
            Thing::Source(i) => {
                if self.studio.selected != Some(i) {
                    self.studio.selected = Some(i);
                    self.glint.trigger(now, GlintKind::Selection, self.reduced);
                }
            }
        }
    }

    /// `thing`'s menu: what the window already does to it, most used first, what
    /// takes it away last.
    fn entries(&self, thing: Thing, now: Timestamp) -> Vec<Entry> {
        let none = Mods::default();
        match thing {
            Thing::Card(i) => {
                let Some(entry) = self.clips.index.entries.get(i) else {
                    return Vec::new();
                };
                let star = if entry.favorite {
                    Icon::Starred
                } else {
                    Icon::Star
                };
                // Several have what can be done to them all.
                let many = self.clips.acting(&entry.id).len() > 1;
                let one = |entry| (!many).then_some(entry);
                [
                    one(Entry::press(Icon::Play, strings::OPEN, Target::Card(i))),
                    Some(Entry::press(star, strings::STAR, Target::CardStar(i)).on(entry.favorite)),
                    one(Entry::press(
                        Icon::Text,
                        strings::RENAME,
                        Target::CardRename(i),
                    )),
                    Some(Entry::press(Icon::Tag, strings::TAG, Target::CardTag(i))),
                    one(Entry::press(
                        Icon::Send,
                        strings::SHARE,
                        Target::CardShare(i),
                    )),
                    Some(Entry::press(Icon::Copy, strings::COPY, Target::CardCopy(i))),
                    one(Entry::press(
                        Icon::Folder,
                        strings::REVEAL,
                        Target::CardReveal(i),
                    )),
                    Some(Entry::press(
                        Icon::Trash,
                        strings::DELETE,
                        Target::CardTrash(i),
                    )),
                ]
                .into_iter()
                .flatten()
                .collect()
            }
            Thing::Clip => {
                let Some(entry) = self.opened_entry() else {
                    return Vec::new();
                };
                let star = if entry.favorite {
                    Icon::Starred
                } else {
                    Icon::Star
                };
                vec![
                    Entry::press(star, strings::STAR, Target::ClipStar).on(entry.favorite),
                    Entry::press(Icon::Text, strings::RENAME, Target::Title),
                    Entry::press(Icon::Copy, strings::COPY, Target::ClipCopy),
                    Entry::press(Icon::Folder, strings::REVEAL, Target::ClipReveal),
                    Entry::press(Icon::Trash, strings::DELETE, Target::ClipTrash),
                ]
            }
            Thing::Piece(i) => {
                let Some(e) = self.editor.as_ref() else {
                    return Vec::new();
                };
                let position = u64::try_from(self.playback.transport.position(now).as_micros())
                    .unwrap_or(u64::MAX);
                let mut out = Vec::new();
                // The razor cuts at the playhead, leaving each side a frame at
                // least: offered while the playhead is that far into this piece.
                let frame = e.grid.frame_us();
                let inside = e.edits().spans().get(i).is_some_and(|span| {
                    position >= span.start + frame && position + frame <= span.end
                });
                if inside {
                    out.push(Entry::key(
                        Icon::Razor,
                        strings::SPLIT,
                        Key::Letter('C'),
                        none,
                    ));
                }
                out.extend([
                    Entry::press(Icon::Plus, strings::FASTER, Target::PieceSpeed(true)),
                    Entry::press(Icon::Minus, strings::SLOWER, Target::PieceSpeed(false)),
                    Entry::key(Icon::Trash, strings::DELETE, Key::Delete, none),
                    Entry::key(
                        Icon::Left,
                        strings::RIPPLE,
                        Key::Delete,
                        Mods {
                            shift: true,
                            ..none
                        },
                    ),
                ]);
                out
            }
            Thing::Title(_) => vec![
                Entry::press(Icon::Plus, strings::BIGGER, Target::TitleSize(true)),
                Entry::press(Icon::Minus, strings::SMALLER, Target::TitleSize(false)),
                Entry::key(Icon::Trash, strings::DELETE, Key::Delete, none),
            ],
            // The clip's picture is what it stretches: the webcam file's has no menu.
            Thing::Scale => {
                let Some(e) = self.editor.as_ref().filter(|e| !e.edits().webcam) else {
                    return Vec::new();
                };
                let on = e.filled();
                let shape = |(icon, fill): (Icon, Fill)| {
                    let to = Target::ScaleTo(Some(fill));
                    Entry::named(icon, fill.to_string().into(), to).on(on == Some(fill))
                };
                let typed = on.is_some_and(|on| FILLS.iter().all(|(_, fill)| *fill != on));
                let custom = Entry::press(Icon::Stretch, strings::CUSTOM, Target::ScaleTo(None));
                FILLS
                    .into_iter()
                    .map(shape)
                    .chain([custom.on(typed)])
                    .collect()
            }
            Thing::Game(i) => {
                let Some(game) = self.chooser().games.into_iter().nth(i) else {
                    return Vec::new();
                };
                if game.exe.is_empty() {
                    return Vec::new();
                }
                // The game being captured is back at once: it is ignored, not
                // removed.
                let mut out = Vec::new();
                if !self.target_exe().eq_ignore_ascii_case(&game.exe) {
                    out.push(Entry::press(
                        Icon::Hidden,
                        strings::REMOVE,
                        Target::ForgetGame(0),
                    ));
                }
                out.push(Entry::press(
                    Icon::Ignore,
                    strings::IGNORE,
                    Target::IgnoreGame(0),
                ));
                out
            }
            Thing::Source(i) => {
                let sources = self.studio.profile.sources();
                let Some(source) = sources.get(i) else {
                    return Vec::new();
                };
                let last = sources.len().saturating_sub(1);
                let mut out = vec![
                    Entry::press(Icon::Hidden, strings::HIDE, Target::Eye(i)).on(!source.visible),
                ];
                // As the lens's: forward while one is above it, back while one is
                // under it.
                if i < last {
                    out.push(Entry::press(
                        Icon::Up,
                        strings::FORWARD,
                        Target::Reorder(true),
                    ));
                }
                if i > 0 {
                    out.push(Entry::press(
                        Icon::Down,
                        strings::BACK,
                        Target::Reorder(false),
                    ));
                }
                out.extend([
                    Entry::press(Icon::MirrorAcross, strings::MIRROR, Target::Mirror(true)),
                    Entry::press(Icon::Lock, strings::LOCK, Target::Lock).on(self.studio.locked(i)),
                    Entry::press(Icon::Trash, strings::REMOVE, Target::Remove),
                ]);
                out
            }
        }
    }

    /// A card's menu stays on its clip where the entries moved under it;
    /// its clip gone, the menu closes, and goes from where it was.
    pub(super) fn keep_menu(&mut self) {
        let Some(menu) = self.context.as_mut() else {
            return;
        };
        let Some(id) = menu.clip.as_ref() else {
            return;
        };
        match self.clips.index.entries.iter().position(|e| &e.id == id) {
            Some(i) => menu.to_card(i),
            None => self.context = None,
        }
    }

    /// An entry chosen: the menu closes, and it does what it names.
    pub(super) fn choose_entry(
        &mut self,
        i: usize,
        now: Timestamp,
        layout: &Layout,
        tokens: &Tokens,
    ) -> Vec<Cmd> {
        let Some(menu) = self.context.take() else {
            return Vec::new();
        };
        let Some(entry) = menu.entries.get(i).cloned() else {
            return Vec::new();
        };
        // A game list's entry adds the program it showed.
        // So does a chooser row's, to the game it showed.
        match entry.does {
            Does::Press(Target::AddSeenGame(list, k)) => {
                return match menu.offered.get(k) {
                    Some(exe) => self.add_game(list, exe.clone()),
                    None => Vec::new(),
                };
            }
            Does::Press(Target::ForgetGame(k) | Target::IgnoreGame(k)) => {
                let Some(exe) = menu.offered.get(k).cloned() else {
                    return Vec::new();
                };
                return if matches!(entry.does, Does::Press(Target::ForgetGame(_))) {
                    self.forget_game(&exe)
                } else {
                    self.ignore_game(&exe)
                };
            }
            _ => {}
        }
        match entry.does {
            Does::Press(target) => self.activate(target, now, layout, tokens),
            Does::Key(key, mods) => self.key(key, mods, now, tokens, layout),
        }
    }

    /// Keys while a menu is open, or the key that opens one. Up and Down walk it,
    /// Enter or Space choose, Escape and Tab close it; the rest wait, as under any
    /// menu. `None` when no menu is open and the key opens none.
    pub(super) fn context_key(
        &mut self,
        key: Key,
        mods: Mods,
        now: Timestamp,
        tokens: &Tokens,
        layout: &Layout,
    ) -> Option<Vec<Cmd>> {
        let opener = key == Key::Menu || (key == Key::F(10) && mods.shift && !mods.ctrl);
        let Some(menu) = self.context.as_mut() else {
            return opener.then(|| self.menu_key(now, layout));
        };
        Some(match key {
            Key::Up | Key::Down => {
                menu.walk(key == Key::Down);
                Vec::new()
            }
            Key::Enter | Key::Space => match menu.lit {
                Some(i) => self.choose_entry(i, now, layout, tokens),
                None => Vec::new(),
            },
            Key::Escape | Key::Tab => {
                self.context = None;
                Vec::new()
            }
            _ if opener => {
                self.context = None;
                Vec::new()
            }
            _ => Vec::new(),
        })
    }
}
