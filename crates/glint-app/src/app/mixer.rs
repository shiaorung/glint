//! Studio's mixer: the strips in effect for the edited game,
//! the one whose settings are open, and each change written where its
//! strip lives. Pure.
//!
//! A source follows the shared mixer (the config's `[audio]`, which System's Audio
//! page edits too) unless the edited game keeps a strip of its own for it, in its
//! profile. Unlinking copies the shared strip into the game; linking again drops
//! the game's copy. The default profile has no game, so its strips are the shared
//! ones.

use glint_core::clock::Timestamp;
use glint_core::config::Config;
use glint_core::ipc::SourceLevel;
use glint_core::mixer::{self, Own, Source, Strip};
use glint_core::tokens::Tokens;

use super::{App, Cmd, Popover, cue};
use crate::settings::Section;
use crate::studio::Edit;
use crate::system::FRACTION_STEP;
use crate::view::Target;

impl App {
    /// The mixer in effect for the edited game: each recorded source and its strip,
    /// in clip order.
    pub fn strips(&self) -> Vec<(Source, Strip)> {
        mixer::strips(&self.config, &self.studio.profile)
    }

    /// The apps with sound open that can be recorded: each not
    /// yet listed, and never the captured game, whose sound is the game's track.
    pub fn addable_sounds(&self) -> Vec<&glint_core::ipc::AppWindow> {
        let game = self
            .status
            .as_ref()
            .and_then(|s| s.target.as_ref())
            .map(|t| t.exe.as_str());
        let listed = &self.config.audio.apps;
        self.studio
            .sounding
            .iter()
            .filter(|a| !game.is_some_and(|g| g.eq_ignore_ascii_case(&a.exe)))
            .filter(|a| {
                !listed
                    .iter()
                    .any(|t| t.exe.trim().eq_ignore_ascii_case(&a.exe))
            })
            .collect()
    }

    /// Records the `i`th of [`App::addable_sounds`] on a track of its own: its strip
    /// joins the mixer, and System's Audio page lists it.
    pub(super) fn add_sound(&mut self, i: usize, now: Timestamp) -> Vec<Cmd> {
        self.popover = None;
        let Some(exe) = self.addable_sounds().get(i).map(|a| a.exe.clone()) else {
            return Vec::new();
        };
        let Some(section) = self.list_app(exe) else {
            return Vec::new();
        };
        self.glint
            .trigger(now, glint_ui::motion::GlintKind::Selection, self.reduced);
        super::system::write(vec![section], cue::CONFIRM)
    }

    /// Whether the edited game keeps its own strip for `source`.
    pub fn owns(&self, source: &Source) -> bool {
        mixer::own(&self.studio.profile, source).is_some()
    }

    /// Whether the edited profile is a game's, which can keep strips of its own.
    pub fn can_own(&self) -> bool {
        !self.studio.profile.exe.is_empty()
    }

    /// Whether the open strip's settings hold the desktop's sound: the game's strip,
    /// where no game is edited and its place is the desktop's.
    pub fn asks_desktop_sound(&self) -> bool {
        self.popover == Some(Popover::Strip(Source::Game)) && !self.can_own()
    }

    /// The strip whose settings are open, while one is: its place in
    /// [`App::strips`], its source and its strip.
    pub fn selected_strip(&self) -> Option<(usize, Source, Strip)> {
        let Some(Popover::Strip(selected)) = &self.popover else {
            return None;
        };
        self.strips()
            .into_iter()
            .enumerate()
            .find(|(_, (source, _))| source == selected)
            .map(|(i, (source, strip))| (i, source, strip))
    }

    /// Takes in the levels the service measured.
    pub(super) fn take_levels(
        &mut self,
        levels: Vec<SourceLevel>,
        now: Timestamp,
        tokens: &Tokens,
    ) {
        for l in levels {
            self.levels
                .entry(l.source)
                .or_default()
                .take(l.level, now, tokens);
        }
    }

    /// Whether a meter still moves at `now`.
    pub(super) fn meters_moving(&self, now: Timestamp, tokens: &Tokens) -> bool {
        self.levels.values().any(|n| n.moving(now, tokens))
    }

    /// Changes the `index`th strip here, without writing it (a drag under way).
    /// `None` when there is no such strip or nothing changed.
    pub(super) fn change_strip(
        &mut self,
        index: usize,
        f: impl FnOnce(&mut Strip),
    ) -> Option<Source> {
        let (source, before) = self.strips().into_iter().nth(index)?;
        let mut strip = before.clone();
        f(&mut strip);
        let strip = strip.sanitized();
        if strip == before {
            return None;
        }
        self.put_strip(&source, strip);
        Some(source)
    }

    /// Writes `source`'s strip where it lives: the game's profile, or the config.
    pub(super) fn write_strip(&mut self, source: &Source, now: Timestamp) -> Vec<Cmd> {
        if self.owns(source) {
            self.send_profile(Edit::Scene, now)
        } else {
            vec![Cmd::SetSection(Box::new(Section::Audio(
                self.config.audio.clone(),
            )))]
        }
    }

    /// Changes the `index`th strip and writes it.
    fn edit_strip(&mut self, index: usize, now: Timestamp, f: impl FnOnce(&mut Strip)) -> Vec<Cmd> {
        match self.change_strip(index, f) {
            Some(source) => self.write_strip(&source, now),
            None => Vec::new(),
        }
    }

    /// Sets `source`'s strip in effect: the game's own where it keeps one, else the
    /// shared one.
    fn put_strip(&mut self, source: &Source, strip: Strip) {
        if let Some(own) = self
            .studio
            .profile
            .mixer
            .iter_mut()
            .find(|o| Source::parse(&o.source) == *source)
        {
            own.strip = strip;
        } else {
            put_shared(&mut self.config, source, &strip);
        }
    }

    /// What a mixer control does; `None` for a control that is not one.
    pub(super) fn mixer_target(
        &mut self,
        target: Target,
        now: Timestamp,
        tokens: &Tokens,
    ) -> Option<Vec<Cmd>> {
        let selected = self.selected_strip();
        Some(match target {
            // Its settings open over everything; a source on the canvas stays
            // selected under them.
            Target::Strip(index) => {
                let Some((source, _)) = self.strips().into_iter().nth(index) else {
                    return Some(Vec::new());
                };
                self.popover = Some(Popover::Strip(source));
                vec![Cmd::Cue(cue::SELECT)]
            }
            // Live under the pointer; written where it is let go.
            Target::Fader(index, at) => {
                self.move_fader(index, at, tokens);
                Vec::new()
            }
            Target::StripMute(index) => self.edit_strip(index, now, |s| s.muted = !s.muted),
            Target::Route(index, track) => self.edit_strip(index, now, |s| s.toggle(track)),
            Target::Mono => match selected {
                Some((i, ..)) => self.edit_strip(i, now, |s| s.mono = !s.mono),
                None => Vec::new(),
            },
            Target::DesktopSound => {
                self.config.audio.desktop = !self.config.audio.desktop;
                super::system::write(vec![Section::Audio(self.config.audio.clone())], cue::SELECT)
            }
            Target::Balance(value) => {
                if let Some((i, ..)) = selected {
                    self.change_strip(i, |s| s.balance = value);
                }
                Vec::new()
            }
            Target::Link(own) => match selected {
                Some((_, source, strip)) => self.link(&source, strip, own, now),
                None => Vec::new(),
            },
            _ => return None,
        })
    }

    /// A fader moved to `at` along its axis (0 to 1), here only.
    pub(super) fn move_fader(&mut self, index: usize, at: f32, tokens: &Tokens) {
        let gain = glint_ui::meter::fader_gain(f64::from(at), tokens);
        self.change_strip(index, |s| s.gain = gain);
    }

    /// The `index`th fader a step up its axis (`up`) or down, from the keys, and
    /// written: a twentieth of its travel, as a System slider steps.
    pub(super) fn step_fader(
        &mut self,
        index: usize,
        up: bool,
        now: Timestamp,
        tokens: &Tokens,
    ) -> Vec<Cmd> {
        let Some((_, strip)) = self.strips().into_iter().nth(index) else {
            return Vec::new();
        };
        let step = if up { FRACTION_STEP } else { -FRACTION_STEP };
        let at = glint_ui::meter::fader_fraction(strip.gain, tokens) + step;
        let gain = glint_ui::meter::fader_gain(at, tokens);
        self.edit_strip(index, now, |s| s.gain = gain)
    }

    /// The selected strip becomes the edited game's own (`own`), or follows the
    /// shared mixer again.
    fn link(&mut self, source: &Source, strip: Strip, own: bool, now: Timestamp) -> Vec<Cmd> {
        if !self.can_own() || own == self.owns(source) {
            return Vec::new();
        }
        let mixer = &mut self.studio.profile.mixer;
        if own {
            mixer.push(Own {
                source: source.id(),
                strip,
            });
        } else {
            mixer.retain(|o| Source::parse(&o.source) != *source);
        }
        let mut out = self.send_profile(Edit::Scene, now);
        out.push(Cmd::Cue(cue::SELECT));
        out
    }
}

/// Sets the shared strip of `source` in `config`.
fn put_shared(config: &mut Config, source: &Source, strip: &Strip) {
    let a = &mut config.audio;
    match source {
        Source::Game => a.game.set_strip(strip),
        Source::Mic => a.mic.set_strip(strip),
        Source::App(exe) => {
            if let Some(app) = a
                .apps
                .iter_mut()
                .find(|x| x.exe.trim().eq_ignore_ascii_case(exe))
            {
                app.set_strip(strip);
            }
        }
    }
}
