//! Fields and their menus: opening a menu, picking from it, typing a
//! value and keeping it, wherever a field is. Each change is written where its
//! value lives: a config section, or the edited game's profile. Pure.

use glint_core::clock::Timestamp;
use glint_core::config::EncoderChoice;
use glint_core::tokens::Tokens;

use super::{App, Cmd, Key, Mods, cue};
use crate::field::{Field, Home, Menu, Typing};
use crate::settings::Section;
use crate::view::{Layout, Target};

impl App {
    /// A field's value now.
    pub fn field_value(&self, field: Field) -> f64 {
        if field.home() == Home::Source {
            return self.studio.part(field);
        }
        if field == Field::Speed {
            return f64::from(self.playback.transport.speed);
        }
        if field == Field::Input {
            let chosen = &self.config.audio.mic.device;
            return self
                .inputs_offered()
                .iter()
                .position(|name| !chosen.is_empty() && name.eq_ignore_ascii_case(chosen))
                .map_or(0.0, |i| (i + 1) as f64);
        }
        if field == Field::Font {
            let chosen = &self.config.look.font;
            let place = self.faces.iter().position(|name| name == chosen);
            return place.unwrap_or(0) as f64;
        }
        let strip = self.selected_strip().map(|(_, _, s)| s).unwrap_or_default();
        field.get(&self.config, &self.studio.profile.output, &strip)
    }

    /// The mics the Input menu offers after Windows' default: each input the
    /// service listed, then the one chosen where it is not connected, so the choice
    /// always shows.
    pub fn inputs_offered(&self) -> Vec<String> {
        let mut names = self
            .status
            .as_ref()
            .map(|s| s.inputs.clone())
            .unwrap_or_default();
        let chosen = &self.config.audio.mic.device;
        if !chosen.is_empty() && !names.iter().any(|n| n.eq_ignore_ascii_case(chosen)) {
            names.push(chosen.clone());
        }
        names
    }

    /// A field's value as its field and its menu show it: a mic or a font by its name.
    pub fn field_label(&self, field: Field, value: f64) -> String {
        if field == Field::Font {
            let face = self.faces.get(value.round().max(0.0) as usize);
            return face.copied().unwrap_or(glint_ui::text::FAMILY).to_owned();
        }
        if field == Field::Input && value >= 0.5 {
            let place = value.round() as usize - 1;
            return self
                .inputs_offered()
                .get(place)
                .cloned()
                .unwrap_or_default();
        }
        field.text(value)
    }

    /// Which of `field`'s presets its menu shows: for the encoder, Glint's
    /// pick, each the machine has, and the one chosen even where it lacks it, so
    /// the choice always shows; for every other field, all.
    pub fn menu_shown(&self, field: Field) -> u32 {
        let named = match field {
            // The default, then a place for each mic offered.
            Field::Input => Some(self.inputs_offered().len() + 1),
            Field::Font => Some(self.faces.len().max(1)),
            _ => None,
        };
        if let Some(places) = named {
            return u32::MAX >> (u32::BITS as usize - places.min(u32::BITS as usize));
        }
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

    /// Sets `field` to `value` and writes it where it lives; nothing when it is
    /// already that.
    pub(super) fn set_field(&mut self, field: Field, value: f64, now: Timestamp) -> Vec<Cmd> {
        if (self.field_value(field) - value).abs() < 1e-9 {
            return Vec::new();
        }
        if field.home() == Home::Playback {
            self.playback.transport.set_speed(value as f32, now);
            return vec![self.sync(now), Cmd::Cue(cue::SELECT)];
        }

        let mut output = self.studio.profile.output;
        let selected = self.selected_strip();
        let mut strip = selected
            .as_ref()
            .map(|(_, _, s)| s.clone())
            .unwrap_or_default();
        // A mic or a font is named from the list as it stands before the change.
        let name = self.field_label(field, value);
        field.set(&mut self.config, &mut output, &mut strip, value);
        if field == Field::Input && value >= 0.5 {
            self.config.audio.mic.device = name;
        } else if field == Field::Font {
            self.config.look.font = name;
        }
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
            Home::System => Section::System(c.system.clone()),
            Home::Look => Section::Look(c.look.clone()),
            Home::Profile => {
                let edit = self.studio.set_output(output);
                return self.send_profile(edit, now);
            }
            Home::Source => {
                let edit = self.studio.set_part(field, value);
                return self.send_profile(edit, now);
            }
            // Set above, before the config is touched.
            Home::Playback => return Vec::new(),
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

    /// The text being typed, wherever that is, and whether it shows chosen.
    fn drafted(&mut self) -> Option<(&mut String, &mut bool)> {
        if self.palette.open {
            return Some((&mut self.palette.query, &mut self.palette.fresh));
        }
        if let Some(draft) = &mut self.words {
            let source = self.studio.profile.sources_mut().get_mut(draft.index);
            let source = source.filter(|s| s.kind == glint_core::scene::Kind::Text)?;
            return Some((&mut source.text.words, &mut draft.fresh));
        }
        if let Some(draft) = &mut self.scene_name {
            let scenes = &mut self.studio.profile.scenes;
            let scene = scenes.iter_mut().find(|s| s.id == draft.id)?;
            return Some((&mut scene.name, &mut draft.fresh));
        }
        if self.tab == super::Tab::Clips {
            if let Some(draft) = self.editor.as_mut().and_then(|e| e.drafting.as_mut()) {
                return Some((&mut draft.title.words, &mut draft.fresh));
            }
            if self.clips.field.is_some() {
                return Some((&mut self.clips.draft, &mut self.clips.draft_fresh));
            }
        }
        let typing = self.typing.as_mut()?;
        Some((&mut typing.text, &mut typing.fresh))
    }

    /// The keys every text field answers, as Windows' own do: with Ctrl, A chooses
    /// all of it, Backspace drops a word and V puts in the clipboard's text; Right
    /// and End go to the end of what shows chosen, to add to it. `None` for the
    /// rest, and while nothing is typed.
    pub(super) fn draft_key(
        &mut self,
        key: Key,
        mods: Mods,
        now: Timestamp,
        layout: &Layout,
        tokens: &Tokens,
    ) -> Option<Vec<Cmd>> {
        let (text, fresh) = self.drafted()?;
        let to_end = matches!(key, Key::Right | Key::Other(glint_core::hotkey::Key::End));
        if to_end && *fresh {
            *fresh = false;
            return Some(Vec::new());
        }
        if !mods.ctrl || mods.alt {
            return None;
        }
        match key {
            Key::Letter('A') => *fresh = !text.is_empty(),
            Key::Letter('V') => return Some(vec![Cmd::PasteText]),
            Key::Backspace => {
                crate::typed::back_word(text, fresh);
                if self.palette.open {
                    self.palette.refind(tokens);
                } else {
                    self.refiltered(now, layout, tokens, |clips| clips.follow_draft());
                }
            }
            _ => return None,
        }
        Some(Vec::new())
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
            // Without a menu it is typed in, as Enter does.
            Key::Space if !field.has_menu() => Some(self.field_pressed(field)),
            Key::Space => Some(self.toggle_menu(field)),
            _ => None,
        }
    }
}
