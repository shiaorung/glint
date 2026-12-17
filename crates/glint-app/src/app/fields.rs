//! Fields and their menus: opening a menu, picking from it, typing a
//! value and keeping it, wherever a field is. Each change is written where its
//! value lives: a config section, or the edited game's profile. Pure.

use glint_core::clock::Timestamp;
use glint_core::config::EncoderChoice;

use super::{App, Cmd, Key, Mods, cue};
use crate::field::{Field, Home, Menu, Typing};
use crate::settings::Section;
use crate::view::Target;

impl App {
    /// A field's value now.
    pub fn field_value(&self, field: Field) -> f64 {
        if field.home() == Home::Source {
            return self.studio.part(field);
        }
        let strip = self.selected_strip().map(|(_, _, s)| s).unwrap_or_default();
        field.get(&self.config, &self.studio.profile.output, &strip)
    }

    /// Sets `field` to `value` and writes it where it lives; nothing when it is
    /// already that.
    /// Which of `field`'s presets its menu shows: for the encoder, Glint's
    /// pick, each the machine has, and the one chosen even where it lacks it, so
    /// the choice always shows; for every other field, all.
    pub fn menu_shown(&self, field: Field) -> u32 {
        if field != Field::Encoder {
            return u32::MAX;
        }
        let chosen = self.config.encode.encoder;
        let offered = self
            .status
            .as_ref()
            .map(|s| s.encoders.as_slice())
            .unwrap_or_default();
        EncoderChoice::ALL
            .iter()
            .enumerate()
            .filter(|(_, c)| {
                **c == EncoderChoice::Auto
                    || **c == chosen
                    || offered.iter().any(|o| o.choice == **c)
            })
            .fold(0, |mask, (i, _)| mask | 1 << i)
    }

    /// An encoder that does not make the codec takes its own first: the software
    /// one makes H.264 only.
    fn fit_codec(&mut self) {
        let e = &mut self.config.encode;
        let makes = self.status.as_ref().and_then(|s| {
            s.encoders
                .iter()
                .find(|o| o.choice == e.encoder)
                .map(|o| o.codecs.clone())
        });
        if let Some(first) = makes
            .filter(|m| !m.contains(&e.codec))
            .and_then(|m| m.first().copied())
        {
            e.codec = first;
        }
    }

    pub(super) fn set_field(&mut self, field: Field, value: f64, now: Timestamp) -> Vec<Cmd> {
        if (self.field_value(field) - value).abs() < 1e-9 {
            return Vec::new();
        }

        let mut output = self.studio.profile.output;
        let selected = self.selected_strip();
        let mut strip = selected
            .as_ref()
            .map(|(_, _, s)| s.clone())
            .unwrap_or_default();
        field.set(&mut self.config, &mut output, &mut strip, value);
        if field == Field::Encoder {
            self.fit_codec();
        }
        let c = &self.config;
        let section = match field.home() {
            Home::Strip => {
                let Some((index, ..)) = selected else {
                    return Vec::new();
                };
                let offset = strip.offset_ms;
                return match self.change_strip(index, |s| s.offset_ms = offset) {
                    Some(source) => {
                        let mut out = self.write_strip(&source, now);
                        out.push(Cmd::Cue(cue::SELECT));
                        out
                    }
                    None => Vec::new(),
                };
            }
            Home::Encode => Section::Encode(c.encode.clone()),
            Home::Audio => Section::Audio(c.audio.clone()),
            Home::Storage => Section::Storage(c.storage.clone()),
            Home::Profile => {
                let edit = self.studio.set_output(output);
                return self.send_profile(edit, now);
            }
            Home::Source => {
                let edit = self.studio.set_part(field, value);
                return self.send_profile(edit, now);
            }
        };
        self.studio.config_height = self.config.encode.height;
        vec![Cmd::SetSection(Box::new(section)), Cmd::Cue(cue::SELECT)]
    }

    /// A field pressed, or Enter on it: a typed one takes a caret, another opens
    /// its menu.
    pub(super) fn field_pressed(&mut self, field: Field) -> Vec<Cmd> {
        if !field.typed() {
            return self.toggle_menu(field);
        }
        if self.typing.as_ref().is_some_and(|t| t.field == field) {
            return Vec::new();
        }
        self.menu = None;
        self.typing = Some(Typing::new(field, self.field_value(field)));
        Vec::new()
    }

    /// Opens `field`'s menu, on its value; closes it when it is open.
    pub(super) fn toggle_menu(&mut self, field: Field) -> Vec<Cmd> {
        self.typing = None;
        if self.menu.is_some_and(|m| m.field == field) {
            self.menu = None;
            return Vec::new();
        }
        self.menu = Some(Menu::showing(
            field,
            self.field_value(field),
            self.menu_shown(field),
        ));
        vec![Cmd::Cue(cue::SELECT)]
    }

    /// The `i`th entry of `field`'s menu chosen: the menu closes and the value is set.
    pub(super) fn pick(&mut self, field: Field, i: usize, now: Timestamp) -> Vec<Cmd> {
        self.menu = None;
        match field.entries(self.menu_shown(field)).get(i) {
            Some(value) => self.set_field(field, *value, now),
            None => Vec::new(),
        }
    }

    /// What is typed is kept, pulled into range; an empty field keeps its value.
    pub(super) fn commit_typing(&mut self, now: Timestamp) -> Vec<Cmd> {
        let Some(typing) = self.typing.take() else {
            return Vec::new();
        };
        match typing.value() {
            Some(value) => self.set_field(typing.field, value, now),
            None => Vec::new(),
        }
    }

    /// Text typed: into the field being typed in, or, on a focused field that
    /// takes typing, the start of a new value. `false` when neither.
    pub(super) fn field_text(&mut self, text: &str) -> bool {
        if let Some(typing) = &mut self.typing {
            typing.typed(text);
            return true;
        }
        if let Some(Target::Field(field)) = self.focus
            && field.typed()
            && text
                .chars()
                .any(|c| c.is_ascii_digit() || (c == '-' && field.signed()))
        {
            let mut typing = Typing::new(field, self.field_value(field));
            typing.typed(text);
            self.typing = Some(typing);
            return true;
        }
        false
    }

    /// Keys while a menu is open or a value is typed, and the arrows and Space on
    /// a focused field. Up raises a value: it goes down the menu, where values
    /// grow. `None` for a key none of these takes (a Ctrl shortcut passes, and
    /// switching tabs keeps what was typed).
    pub(super) fn field_key(&mut self, key: Key, mods: Mods, now: Timestamp) -> Option<Vec<Cmd>> {
        if mods.ctrl {
            return None;
        }
        if let Some(menu) = &mut self.menu {
            return Some(match key {
                Key::Up | Key::Down => {
                    menu.walk(key == Key::Down);
                    Vec::new()
                }
                Key::Enter | Key::Space => {
                    let (field, at) = (menu.field, menu.at);
                    self.pick(field, at, now)
                }
                Key::Escape => {
                    self.menu = None;
                    Vec::new()
                }
                _ => Vec::new(),
            });
        }
        if let Some(typing) = &mut self.typing {
            let field = typing.field;
            return Some(match key {
                Key::Enter => self.commit_typing(now),
                Key::Escape => {
                    self.typing = None;
                    Vec::new()
                }
                Key::Backspace | Key::Delete => {
                    typing.back();
                    Vec::new()
                }
                Key::Up | Key::Down => {
                    let from = typing.value().unwrap_or_else(|| self.field_value(field));
                    self.typing = None;
                    self.set_field(field, field.step(from, key == Key::Up), now)
                }
                // Typed keys arrive as text; nothing else acts while typing.
                _ => Vec::new(),
            });
        }
        let Some(Target::Field(field)) = self.focus else {
            return None;
        };
        match key {
            Key::Up | Key::Down => {
                let shown = field.entries(self.menu_shown(field));
                let to = field.step_in(self.field_value(field), key == Key::Up, &shown);
                Some(self.set_field(field, to, now))
            }
            Key::Space => Some(self.toggle_menu(field)),
            _ => None,
        }
    }
}
