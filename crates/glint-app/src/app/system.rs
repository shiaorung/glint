//! The System tab's decisions: each control changes the config the
//! app holds and says which section to write; the shell writes it, and the service
//! picks it up. Pure.

use glint_core::clock::Timestamp;
use glint_core::hotkey::Modifiers;
use glint_core::tokens::Tokens;

use super::{App, Cmd, Key, Mods, cue};
use crate::coast::Scroller;
use crate::settings::Section;
use crate::system::{
    DISPLAY_LIST, Dial, Pick, combo, games, games_mut, set_combo, step_length, toggle_track,
};
use crate::view::{Layout, Target};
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

impl App {
    /// What a System control does, or `None` when `target` is not one.
    pub(super) fn system_target(
        &mut self,
        target: Target,
        now: Timestamp,
        tokens: &Tokens,
    ) -> Option<Vec<Cmd>> {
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
            Target::AddGame(list) => vec![Cmd::PickExe(Pick::Games(list))],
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
            Target::Startup => match self.system.startup {
                Some(on) => vec![Cmd::SetStartup(!on), Cmd::Cue(cue::SELECT)],
                None => Vec::new(),
            },
            Target::UpdateCheck => {
                c.system.update_check = !c.system.update_check;
                if !c.system.update_check {
                    self.system.release = None;
                }
                write(vec![Section::System(c.system.clone())], cue::SELECT)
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
            Target::CanvasRuns(runs) => {
                if c.studio.canvas == runs {
                    return Some(Vec::new());
                }
                c.studio.canvas = runs;
                let section = Section::Studio(c.studio);
                self.frost_to(!self.canvas_runs(), now, tokens);
                write(vec![section], cue::SELECT)
            }
            Target::Meters(runs) => {
                if c.studio.meters == runs {
                    return Some(Vec::new());
                }
                c.studio.meters = runs;
                write(vec![Section::Studio(c.studio)], cue::SELECT)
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

    /// The next (or previous) save length for save hotkey `i`, written.
    fn step_length(&mut self, i: usize, forward: bool) -> Vec<Cmd> {
        let c = &mut self.config;
        let buffer = c.buffer.seconds;
        let slot = if i == 0 {
            &mut c.save.seconds
        } else {
            &mut c.save.secondary_seconds
        };
        // Steps from the length shown, which the buffer may cap below the one chosen.
        let shown = (*slot).min(buffer);
        let next = step_length(shown, buffer, forward);
        if next == shown {
            return Vec::new();
        }
        *slot = next;
        write(vec![Section::Save(c.save.clone())], cue::SELECT)
    }

    /// A slider was let go: write what it moved.
    pub(super) fn dial_released(&mut self, dial: Dial) -> Vec<Cmd> {
        if !dial.live(&self.config) {
            return Vec::new();
        }
        write(dial.sections(&self.config), cue::SELECT)
    }

    /// Lists the app `exe` to record, once (names compare without case): in
    /// the mix on track 1, and on a track of its own while one is free. The section
    /// to write, if it was listed.
    pub(super) fn list_app(&mut self, exe: String) -> Option<Section> {
        let c = &mut self.config;
        if c.audio
            .apps
            .iter()
            .any(|a| a.exe.trim().eq_ignore_ascii_case(&exe))
        {
            return None;
        }
        let own = glint_core::mixer::free_track(c);
        c.audio.apps.push(glint_core::config::AppTrack {
            exe,
            tracks: std::iter::once(1).chain(own).collect(),
            ..glint_core::config::AppTrack::default()
        });
        Some(Section::Audio(c.audio.clone()))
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
        if pick == Pick::Games(DISPLAY_LIST) {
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
        let section = match pick {
            Pick::AppTrack => match self.list_app(name) {
                Some(section) => section,
                None => return Vec::new(),
            },
            Pick::Games(list) => {
                let c = &mut self.config;
                if games(c, list).iter().any(|g| g.eq_ignore_ascii_case(&name)) {
                    return Vec::new();
                }
                games_mut(c, list).push(name);
                Section::Games(c.games.clone())
            }
        };
        write(vec![section], cue::CONFIRM)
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
        use glint_core::config::{Config, Overlay};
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
