//! The System tab's decisions: each control changes the config the
//! app holds and says which section to write; the shell writes it, and the service
//! picks it up. Pure.

use glint_core::clock::Timestamp;
use glint_core::config::{Config, limits};
use glint_core::hotkey::Modifiers;
use glint_core::tokens::Tokens;

use glint_ui::icons::Icon;
use glint_ui::strings;

use super::{App, Cmd, Key, Mods, cue};
use crate::coast::Scroller;
use crate::context::{Context, Entry};
use crate::settings::Section;
use crate::system::{
    AFTER_LENGTH, DISPLAY_LIST, Dial, Pick, combo, games, games_mut, set_combo, step_length,
    toggle_track,
};
use crate::view::{Layout, Target};
use crate::writer::Change;
use glint_core::ipc::Request;

/// What a key does to a key combination being set.
enum Combo {
    /// Enter: it is kept.
    Keep,
    /// Escape: it is left as it was.
    Leave,
    /// It was cleared or replaced, or the key does nothing: what to do.
    Typed(Vec<Cmd>),
}

/// The band of System's page a control is brought into: its view, `space.xl` in
/// from each edge.
pub(super) fn kept_clear(layout: &Layout, tokens: &Tokens) -> (f64, f64) {
    let (view, margin) = (layout.system.view, tokens.space.xl);
    (view.y + margin, view.y + view.h - margin)
}

/// Writes `sections` and plays `cue`.
pub(super) fn write(sections: Vec<Section>, cue: &'static str) -> Vec<Cmd> {
    let mut cmds: Vec<Cmd> = sections
        .into_iter()
        .map(|s| Cmd::SetSection(Box::new(s)))
        .collect();
    cmds.push(Cmd::Cue(cue));
    cmds
}

/// Turns starting with Windows from what Windows says it is, where it says.
pub(super) fn turn_startup(is: Option<bool>) -> Vec<Cmd> {
    is.map_or_else(Vec::new, |on| {
        vec![Cmd::SetStartup(!on), Cmd::Cue(cue::SELECT)]
    })
}

impl App {
    /// What a System control does, or `None` when `target` is not one.
    pub(super) fn system_target(
        &mut self,
        target: Target,
        now: Timestamp,
        tokens: &Tokens,
    ) -> Option<Vec<Cmd>> {
        let reviewed = self.unix_ms(now);
        let c = &mut self.config;
        let cmds = match target {
            Target::Bind(i) => {
                self.system.binding = Some((i, combo(&c.hotkeys, i).to_owned()));
                Vec::new()
            }
            Target::Length(i) => return Some(self.step_length(i, true)),
            Target::TrackOn(i) => {
                toggle_track(c, i);
                write(vec![Section::Audio(c.audio.clone())], cue::SELECT)
            }
            Target::Dial(dial, at) => {
                if dial.live(c) {
                    dial.set_fraction(c, f64::from(at));
                }
                Vec::new()
            }
            Target::DropApp(i) if i >= 2 && i - 2 < c.audio.apps.len() => {
                c.audio.apps.remove(i - 2);
                write(vec![Section::Audio(c.audio.clone())], cue::DELETE)
            }
            Target::AddApp => vec![Cmd::PickExe(Pick::AppTrack)],
            Target::BrowseGame(list) => vec![Cmd::PickExe(Pick::Games(list))],
            // The service keeps this list: it is asked, and the copy here follows.
            Target::DropGame(DISPLAY_LIST, k) => {
                let Some(exe) = self
                    .profiles
                    .as_mut()
                    .filter(|p| k < p.display.len())
                    .map(|p| p.display.remove(k))
                else {
                    return Some(Vec::new());
                };
                vec![
                    Cmd::Ask(Request::CaptureByDisplay {
                        exe,
                        display: false,
                    }),
                    Cmd::Cue(cue::DELETE),
                ]
            }
            Target::DropGame(list, k) if k < games(c, list).len() => {
                games_mut(c, list).remove(k);
                write(vec![Section::Games(c.games.clone())], cue::DELETE)
            }
            Target::Startup => turn_startup(self.system.startup),
            Target::Review => {
                c.system.review = !c.system.review;
                // The clips from here on, not every one there is.
                self.reviewed_ms = reviewed;
                write(vec![Section::System(c.system.clone())], cue::SELECT)
            }
            Target::UpdateCheck => {
                c.system.update_check = !c.system.update_check;
                if !c.system.update_check {
                    self.system.release = None;
                }
                write(vec![Section::System(c.system.clone())], cue::SELECT)
            }
            Target::After | Target::PerGame | Target::CopySaved => {
                let on = match target {
                    Target::After => &mut c.save.after,
                    Target::PerGame => &mut c.save.per_game,
                    _ => &mut c.save.copy,
                };
                *on = !*on;
                write(vec![Section::Save(c.save.clone())], cue::SELECT)
            }
            Target::CleanUp => {
                c.storage.clean = !c.storage.clean;
                write(vec![Section::Storage(c.storage.clone())], cue::SELECT)
            }
            Target::Release => vec![Cmd::OpenRelease],
            Target::PasteWebhook => vec![Cmd::PasteWebhook],
            Target::ClearWebhook => vec![Cmd::ClearWebhook, Cmd::Cue(cue::DELETE)],
            Target::Logs => vec![Cmd::OpenLogs],
            Target::Folder => vec![Cmd::PickFolder],
            Target::Arrange(arrangement) => {
                if c.window.arrangement == arrangement {
                    return Some(Vec::new());
                }
                c.window.arrangement = arrangement;
                write(vec![Section::Window(c.window.clone())], cue::SELECT)
            }
            Target::Appearance(appearance) => {
                if c.look.appearance == appearance {
                    return Some(Vec::new());
                }
                c.look.appearance = appearance;
                write(vec![Section::Look(c.look.clone())], cue::SELECT)
            }
            Target::CanvasRuns(runs) => {
                if c.studio.canvas == runs {
                    return Some(Vec::new());
                }
                c.studio.canvas = runs;
                write(vec![Section::Studio(c.studio)], cue::SELECT)
            }
            Target::Meters(runs) => {
                if c.studio.meters == runs {
                    return Some(Vec::new());
                }
                c.studio.meters = runs;
                write(vec![Section::Studio(c.studio)], cue::SELECT)
            }
            Target::Rounded => {
                c.window.rounded = !c.window.rounded;
                write(vec![Section::Window(c.window.clone())], cue::SELECT)
            }
            Target::IslandOpens(opens) => {
                if c.window.island == opens {
                    return Some(Vec::new());
                }
                c.window.island = opens;
                write(vec![Section::Window(c.window.clone())], cue::SELECT)
            }
            Target::Page(page) => return Some(self.system_page(page, now, tokens, false)),
            Target::Cursor => {
                c.capture.cursor = !c.capture.cursor;
                write(vec![Section::Capture(c.capture.clone())], cue::SELECT)
            }
            Target::Desktop => {
                c.capture.desktop = !c.capture.desktop;
                write(vec![Section::Capture(c.capture.clone())], cue::SELECT)
            }
            Target::Mode(mode) => {
                if c.capture.mode == mode {
                    return Some(Vec::new());
                }
                c.capture.mode = mode;
                write(vec![Section::Capture(c.capture.clone())], cue::SELECT)
            }
            Target::Rate(rate) => {
                if c.encode.rate_control == rate {
                    return Some(Vec::new());
                }
                c.encode.rate_control = rate;
                write(vec![Section::Encode(c.encode.clone())], cue::SELECT)
            }
            Target::Lookahead => {
                c.encode.lookahead = !c.encode.lookahead;
                write(vec![Section::Encode(c.encode.clone())], cue::SELECT)
            }
            Target::PsychoVisual => {
                c.encode.psycho_visual = !c.encode.psycho_visual;
                write(vec![Section::Encode(c.encode.clone())], cue::SELECT)
            }
            Target::Shown(panel) => {
                let hidden = &mut c.window.hidden;
                if hidden.contains(&panel) {
                    hidden.retain(|p| *p != panel);
                } else {
                    hidden.push(panel);
                }
                write(vec![Section::Window(c.window.clone())], cue::SELECT)
            }
            _ => return None,
        };
        Some(cmds)
    }

    /// Shows a settings page from its top; a menu on the old one closes. The
    /// list's light glides there from where it shows, faster when the keyboard
    /// stepped to it.
    pub(super) fn system_page(
        &mut self,
        page: crate::system::Page,
        now: Timestamp,
        tokens: &Tokens,
        keyboard: bool,
    ) -> Vec<Cmd> {
        if self.system.page == page {
            return Vec::new();
        }
        let place = |p: crate::system::Page| {
            crate::system::Page::ALL
                .iter()
                .position(|x| *x == p)
                .unwrap_or(0) as f64
        };
        let was = self.page_pill.place(place(self.system.page), now);
        let motion = &tokens.motion.pages;
        let spring = if keyboard {
            motion.keyboard
        } else {
            motion.spring
        };
        self.page_pill
            .go(was, place(page), now, spring, tokens, self.reduced);
        self.system.page = page;
        self.system.scroll = 0.0;
        self.system.entered = Some((now, keyboard));
        self.menu = None;
        vec![Cmd::Cue(cue::SELECT)]
    }

    /// The games seen or set up, the most recently captured first.
    pub fn known_games(&self) -> Vec<glint_core::profiles::Seen> {
        self.profiles
            .as_ref()
            .map(glint_core::profiles::Profiles::known)
            .unwrap_or_default()
    }

    /// Length `i` ([`Target::Length`]) as it runs: the buffer caps what is saved of it.
    pub fn length(&self, i: usize) -> u32 {
        let c = &self.config;
        match i {
            0 => c.saves().seconds,
            1 => c.saves().secondary_seconds,
            AFTER_LENGTH => c.save.after_seconds,
            _ => {
                let games = self.known_games();
                let game = games.get(i - AFTER_LENGTH - 1);
                c.save_seconds(game.map_or("", |g| &g.exe))
            }
        }
    }

    /// The next (or previous) length `i`, written.
    fn step_length(&mut self, i: usize, forward: bool) -> Vec<Cmd> {
        // Steps from the length shown, which the buffer may cap below the one chosen.
        let shown = self.length(i);
        let most = if i == AFTER_LENGTH {
            limits::AFTER_S.1
        } else {
            self.config.buffer.seconds
        };
        let next = step_length(shown, most, forward);
        if next == shown {
            return Vec::new();
        }
        let game = (i > AFTER_LENGTH)
            .then(|| self.known_games().into_iter().nth(i - AFTER_LENGTH - 1))
            .flatten();
        let save = &mut self.config.save;
        match (i, game) {
            (0, _) => save.seconds = next,
            (1, _) => save.secondary_seconds = next,
            (AFTER_LENGTH, _) => save.after_seconds = next,
            (_, Some(game)) => save.set_game(&game.exe, next),
            (_, None) => return Vec::new(),
        }
        write(vec![Section::Save(save.clone())], cue::SELECT)
    }

    /// A slider was let go: write what it moved.
    pub(super) fn dial_released(&mut self, dial: Dial) -> Vec<Cmd> {
        if !dial.live(&self.config) {
            return Vec::new();
        }
        write(dial.sections(&self.config), cue::SELECT)
    }

    /// Lists the app `exe` to record. The section to write, if it was listed.
    pub(super) fn list_app(&mut self, exe: String) -> Option<Section> {
        crate::system::list_app(&mut self.config, exe)
            .then(|| Section::Audio(self.config.audio.clone()))
    }

    /// A program came back from the picker: list it once (names compare without case).
    pub(super) fn exe_picked(&mut self, pick: Pick, path: Option<&str>) -> Vec<Cmd> {
        let Some(name) = path.and_then(|p| {
            std::path::Path::new(p)
                .file_name()
                .and_then(|n| n.to_str())
                .map(str::to_owned)
        }) else {
            return Vec::new();
        };
        let section = match pick {
            Pick::AppTrack => match self.list_app(name) {
                Some(section) => section,
                None => return Vec::new(),
            },
            Pick::Games(list) => return self.add_game(list, name),
        };
        write(vec![section], cue::CONFIRM)
    }

    /// A game list's add, pressed: a menu of the games seen that it does not hold,
    /// under the button and lined up with its right, as many as the window fits,
    /// then Browse; with none, the program picker at once.
    pub(super) fn add_game_pressed(
        &mut self,
        list: usize,
        now: Timestamp,
        layout: &Layout,
        tokens: &Tokens,
    ) -> Vec<Cmd> {
        let games = self.addable_games(list);
        let button = layout
            .regions()
            .iter()
            .rev()
            .find(|(_, t)| *t == Target::AddGame(list))
            .map(|(r, _)| *r);
        let Some(button) = button.filter(|_| !games.is_empty()) else {
            return vec![Cmd::PickExe(Pick::Games(list))];
        };
        let (t, s) = (&tokens.layout, &tokens.space);
        let fits = ((layout.size.1 - 2.0 * (s.sm + s.xs)) / t.row)
            .floor()
            .max(2.0) as usize;
        let games: Vec<_> = games.into_iter().take(fits - 1).collect();
        let offered = games.iter().map(|g| g.exe.clone()).collect();
        let mut entries: Vec<Entry> = games
            .into_iter()
            .enumerate()
            .map(|(k, g)| {
                let name = if g.name.trim().is_empty() {
                    g.exe
                } else {
                    g.name
                };
                Entry::named(Icon::Gamepad, name.into(), Target::AddSeenGame(list, k))
            })
            .collect();
        entries.push(Entry::press(
            Icon::Folder,
            strings::BROWSE,
            Target::BrowseGame(list),
        ));
        self.context = None;
        let mut out = self.close_for_menu(now);
        self.context = Some(Context {
            at: (button.x + button.w - t.menu, button.y + button.h + s.xs),
            entries,
            lit: None,
            clip: None,
            offered,
        });
        out.push(Cmd::Cue(cue::SELECT));
        out
    }

    /// The games seen that game list `list` does not hold yet, the most recently
    /// captured first: what its menu offers.
    pub fn addable_games(&self, list: usize) -> Vec<glint_core::profiles::Seen> {
        let held: &[String] = if list == DISPLAY_LIST {
            self.profiles.as_ref().map_or(&[], |p| &p.display)
        } else {
            games(&self.config, list)
        };
        self.known_games()
            .into_iter()
            .filter(|g| !held.iter().any(|h| h.eq_ignore_ascii_case(&g.exe)))
            .collect()
    }

    /// Lists program `name` on game list `list`, once (names compare without case).
    pub(super) fn add_game(&mut self, list: usize, name: String) -> Vec<Cmd> {
        if list == DISPLAY_LIST {
            let added = self
                .profiles
                .as_mut()
                .map(|p| p.capture_by_display(&name, true));
            if added == Some(false) {
                return Vec::new();
            }
            return vec![
                Cmd::Ask(Request::CaptureByDisplay {
                    exe: name,
                    display: true,
                }),
                Cmd::Cue(cue::CONFIRM),
            ];
        }
        let c = &mut self.config;
        if games(c, list).iter().any(|g| g.eq_ignore_ascii_case(&name)) {
            return Vec::new();
        }
        games_mut(c, list).push(name);
        write(vec![Section::Games(c.games.clone())], cue::CONFIRM)
    }

    /// Puts program `exe` on Ignore from Studio's chooser, and off Record, which
    /// would otherwise win over it; Studio leaves it if it was edited.
    pub(super) fn ignore_game(&mut self, exe: &str) -> Vec<Cmd> {
        let c = &mut self.config;
        c.games.allow.retain(|g| !g.eq_ignore_ascii_case(exe));
        if !c.games.ignore.iter().any(|g| g.eq_ignore_ascii_case(exe)) {
            c.games.ignore.push(exe.to_owned());
        }
        let mut out = write(vec![Section::Games(c.games.clone())], cue::CONFIRM);
        out.extend(self.left_chooser(exe));
        out
    }

    /// Every key while the overlay's interact keys are being set, as a
    /// hotkey's: Enter keeps them, Escape leaves them as they were, Backspace or
    /// Delete turns them off, and a key with its modifiers is the new keys. Modifiers
    /// alone come with [`Self::hold_modifiers`]. `None` when they are not being set.
    fn holding_key(&mut self, key: Key, mods: Mods) -> Option<Vec<Cmd>> {
        let pending = self.system.holding.as_mut()?;
        Some(match Self::combo_key(pending, key, mods) {
            Combo::Keep => {
                let text = std::mem::take(pending);
                self.system.holding = None;
                self.overlay.interact = text;
                vec![
                    Cmd::SetOverlay(Box::new(self.overlay.clone())),
                    Cmd::Cue(cue::CONFIRM),
                ]
            }
            Combo::Leave => {
                self.system.holding = None;
                Vec::new()
            }
            Combo::Typed(cmds) => cmds,
        })
    }

    /// A key while a combination is being set into `pending`: Enter keeps it,
    /// Escape leaves it as it was, Backspace or Delete empties it (turns it off),
    /// and a key with its modifiers replaces it.
    fn combo_key(pending: &mut String, key: Key, mods: Mods) -> Combo {
        match key {
            Key::Enter => Combo::Keep,
            Key::Escape => Combo::Leave,
            Key::Backspace | Key::Delete => {
                pending.clear();
                Combo::Typed(vec![Cmd::Cue(cue::SELECT)])
            }
            _ => Combo::Typed(match Self::as_hotkey(key, mods) {
                Some(text) => {
                    *pending = text;
                    vec![Cmd::Cue(cue::SELECT)]
                }
                None => Vec::new(),
            }),
        }
    }

    /// The modifiers held changed from `was` to `now` while the interact keys are
    /// being set: pressed from none, they start new keys; pressed while
    /// others are held, they join them; let go, the keys stay as they were. Keys
    /// with a key in them are left alone until a new press starts over.
    pub(super) fn hold_modifiers(&mut self, was: Mods, now: Mods) {
        let Some(pending) = self.system.holding.as_mut() else {
            return;
        };
        let held = |m: Mods| Modifiers {
            ctrl: m.ctrl,
            alt: m.alt,
            shift: m.shift,
            win: m.win,
        };
        let (was, now) = (held(was), held(now));
        if now.is_empty() {
            return;
        }
        let so_far = glint_core::hotkey::Hold::parse(pending);
        let keys = if was.is_empty() {
            now
        } else {
            match so_far {
                Some(h) if h.key.is_some() => return,
                Some(h) => Modifiers {
                    ctrl: h.modifiers.ctrl || now.ctrl,
                    alt: h.modifiers.alt || now.alt,
                    shift: h.modifiers.shift || now.shift,
                    win: h.modifiers.win || now.win,
                },
                None => now,
            }
        };
        *pending = keys.text();
    }

    /// Every key while a hotkey is being set: Enter keeps it, Escape leaves it as it
    /// was, Backspace or Delete turns it off. `None` when none is being set.
    pub(super) fn binding_key(&mut self, key: Key, mods: Mods) -> Option<Vec<Cmd>> {
        if let Some(cmds) = self.holding_key(key, mods) {
            return Some(cmds);
        }
        if let Some((i, pending)) = &mut self.system.binding {
            let i = *i;
            return Some(match Self::combo_key(pending, key, mods) {
                Combo::Keep => {
                    let text = std::mem::take(pending);
                    self.system.binding = None;
                    set_combo(&mut self.config.hotkeys, i, &text);
                    if i == 0 {
                        self.hotkey = text;
                    }
                    write(
                        vec![Section::Hotkeys(self.config.hotkeys.clone())],
                        cue::CONFIRM,
                    )
                }
                Combo::Leave => {
                    self.system.binding = None;
                    Vec::new()
                }
                Combo::Typed(cmds) => cmds,
            });
        }
        None
    }

    /// `changes` could not be written: each control shows what its setting is again
    /// (`had`), and the failed cue says so, once for all of them.
    pub(super) fn unwritten(&mut self, changes: &[Change], had: &Config) -> Vec<Cmd> {
        let mut back = false;
        for change in changes {
            back |= self.put_back(change, had);
        }
        back.then_some(Cmd::Cue(cue::FAILED)).into_iter().collect()
    }

    /// What `change` set shows as `had` has it again, unless it was changed since: that
    /// has its own answer. Whether anything shows otherwise now.
    fn put_back(&mut self, change: &Change, had: &Config) -> bool {
        match change {
            Change::SaveHotkey(keys) => {
                let back = self.hotkey == *keys && *keys != had.hotkeys.save;
                if back {
                    // The welcome keeps the keys that were pressed: those the file has may
                    // be another program's, and it would never go on.
                    if self.first_run.is_none() {
                        self.hotkey.clone_from(&had.hotkeys.save);
                    }
                    self.config.hotkeys.save.clone_from(&had.hotkeys.save);
                }
                back
            }
            Change::ClipsFolder(folder) => {
                let back = self.folder == *folder && *folder != had.clips.folder;
                if back {
                    // Without one of the user's own, the service says where clips go.
                    let own = Some(&had.clips.folder).filter(|f| !f.is_empty());
                    let root = self.status.as_ref().map(|s| &s.clips_root);
                    self.folder = own.or(root).cloned().unwrap_or_default();
                }
                back
            }
            Change::Overlay(overlay) => {
                let back = self.overlay == **overlay && self.overlay != had.overlay;
                if back {
                    self.overlay = had.overlay.clone();
                }
                back
            }
            Change::Section(section) => {
                let keys = self.config.hotkeys.save.clone();
                let back = section.put_back(&mut self.config, had);
                // Shown beside the settings too.
                if self.hotkey == keys {
                    self.hotkey.clone_from(&self.config.hotkeys.save);
                }
                self.studio.config_height = self.config.encode.height;
                back
            }
            // A size chosen for a share is the app's own to send along, kept or not; and
            // the cache is not a setting.
            Change::Cap { .. } | Change::Cache(_) => false,
        }
    }

    /// An arrow on a focused System slider or save length: one step. `None` when
    /// the focus is on neither.
    pub(super) fn system_arrow(&mut self, key: Key) -> Option<Vec<Cmd>> {
        let up = match key {
            Key::Right | Key::Up => true,
            Key::Left | Key::Down => false,
            _ => return None,
        };
        match self.focus? {
            Target::Dial(dial, _) if dial.live(&self.config) => {
                dial.nudge(&mut self.config, up);
                Some(self.dial_released(dial))
            }
            Target::Length(i) => Some(self.step_length(i, up)),
            _ => None,
        }
    }

    /// Brings the focused control into view when the keyboard moved it off, gliding
    /// there as a wheel's notch does.
    pub(super) fn system_show_focus(&mut self, layout: &Layout, now: Timestamp, tokens: &Tokens) {
        // The list of pages does not scroll with the page, nor the overlay's canvas.
        let Some(focus) = self.focus.filter(|f| !crate::system_view::pinned(*f)) else {
            return;
        };
        let Some((r, _)) = layout.order.iter().find(|(_, t)| t.same(focus)) else {
            return;
        };
        let band = kept_clear(layout, tokens);
        let max = layout.system.max_scroll();
        self.bring_into_view(Scroller::System, *r, band, max, tokens, Some(now));
    }

    /// A changed setting's mark pressed: each of its row's controls
    /// that shows something else than with the defaults goes back, written as
    /// that control writes it, with one cue. The keyboard, if it was on the mark,
    /// moves to the row's first control, since the mark goes.
    pub(super) fn system_reset(
        &mut self,
        i: usize,
        now: Timestamp,
        layout: &Layout,
        tokens: &Tokens,
    ) -> Vec<Cmd> {
        use crate::system_view::{changed, reading, switched_with};
        use glint_core::config::Overlay;
        let Some(mark) = layout.system.marks.get(i) else {
            return Vec::new();
        };
        let defaults = (Config::default(), Overlay::default());
        let (config, overlay) = (&defaults.0, &defaults.1);
        let mut out = Vec::new();
        for &target in &mark.targets {
            if !changed(self, &defaults, target) {
                continue;
            }
            out.extend(match target {
                Target::Field(f) | Target::Open(f) => {
                    let to = f.get(
                        config,
                        &glint_core::profiles::Output::default(),
                        &glint_core::mixer::Strip::default(),
                    );
                    self.set_field(f, to, now)
                }
                Target::Dial(dial, _) => {
                    dial.set_fraction(&mut self.config, dial.fraction(config));
                    self.dial_released(dial)
                }
                Target::Knob(knob, _) => {
                    let at = knob.fraction(overlay);
                    self.change_overlay(|o| knob.set_fraction(o, at))
                }
                // A switch turns; of a segment's parts, the one the defaults choose
                // is pressed.
                t if switched_with(config, overlay, t).is_some()
                    || reading(config, overlay, t) == Some(1.0) =>
                {
                    self.system_target(t, now, tokens).unwrap_or_default()
                }
                _ => Vec::new(),
            });
        }
        if self.focus == Some(Target::Reset(i)) {
            self.focus = mark.targets.first().copied();
        }
        (self.hover, self.under) = (Target::None, Target::None);
        out.retain(|c| !matches!(c, Cmd::Cue(_)));
        if !out.is_empty() {
            out.push(Cmd::Cue(cue::SELECT));
        }
        out
    }

    /// Whether the shell found a newer Glint (only kept while the check is on).
    pub(super) fn release_found(&mut self, version: Option<String>, _now: Timestamp) {
        self.system.release = version.filter(|_| self.config.system.update_check);
    }
}
