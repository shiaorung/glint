//! Hotkey text, like `Alt+Shift+F10`, parsed into modifiers and a key. Platform code
//! maps [`Key`] to its own key codes.

use std::fmt;

/// Modifier keys held with the key.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
#[expect(
    clippy::struct_excessive_bools,
    reason = "the four modifier keys, each held or not on its own"
)]
pub struct Modifiers {
    /// Ctrl.
    pub ctrl: bool,
    /// Alt.
    pub alt: bool,
    /// Shift.
    pub shift: bool,
    /// The Windows key.
    pub win: bool,
}

/// The non-modifier key.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Key {
    /// F1 to F24.
    F(u8),
    /// A to Z, uppercase.
    Letter(char),
    /// 0 to 9 on the main row.
    Digit(u8),
    /// Print Screen.
    PrintScreen,
    /// Scroll Lock.
    ScrollLock,
    /// Pause / Break.
    Pause,
    /// Insert.
    Insert,
    /// Delete.
    Delete,
    /// Home.
    Home,
    /// End.
    End,
    /// Page Up.
    PageUp,
    /// Page Down.
    PageDown,
    /// Numeric keypad 0 to 9.
    Numpad(u8),
}

/// A parsed hotkey.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Hotkey {
    /// Modifiers.
    pub modifiers: Modifiers,
    /// Key.
    pub key: Key,
}

/// Why hotkey text could not be read.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum HotkeyError {
    /// Empty text, which means "disabled" to callers that allow it.
    #[error("no hotkey")]
    Empty,
    /// A part is not a known modifier or key.
    #[error("`{0}` is not a key")]
    UnknownKey(String),
    /// Only modifiers, or two keys.
    #[error("a hotkey needs exactly one non-modifier key")]
    KeyCount,
    /// A bare letter or digit would steal ordinary typing.
    #[error("letters, digits and the keypad need Ctrl, Alt or Win")]
    NeedsModifier,
}

impl Modifiers {
    /// Parses modifiers alone, like `Ctrl+Shift` (same names as [`Hotkey::parse`]).
    /// `None` for empty text, or any part that is not a modifier.
    pub fn parse(text: &str) -> Option<Self> {
        let text = text.trim();
        if text.is_empty() {
            return None;
        }
        let mut m = Self::default();
        for part in text.split('+').map(str::trim) {
            if !m.set(&part.to_ascii_lowercase()) {
                return None;
            }
        }
        Some(m)
    }

    /// Sets the modifier named `lower` (lowercase; `control` means Ctrl, `windows`
    /// and `super` mean Win). Whether it named one.
    fn set(&mut self, lower: &str) -> bool {
        let flag = match lower {
            "ctrl" | "control" => &mut self.ctrl,
            "alt" => &mut self.alt,
            "shift" => &mut self.shift,
            "win" | "windows" | "super" => &mut self.win,
            _ => return false,
        };
        *flag = true;
        true
    }

    /// Whether none is set.
    pub fn is_empty(&self) -> bool {
        !(self.ctrl || self.alt || self.shift || self.win)
    }

    /// Canonical text, in Ctrl, Alt, Shift, Win order (empty when none is set).
    pub fn text(&self) -> String {
        [
            (self.ctrl, "Ctrl"),
            (self.alt, "Alt"),
            (self.shift, "Shift"),
            (self.win, "Win"),
        ]
        .iter()
        .filter(|(on, _)| *on)
        .map(|(_, name)| *name)
        .collect::<Vec<_>>()
        .join("+")
    }
}

impl Hotkey {
    /// Parses text like `Ctrl+Alt+S`, case-insensitive, `+` separated. `Control`
    /// means Ctrl; `Windows` and `Super` mean Win.
    pub fn parse(text: &str) -> Result<Self, HotkeyError> {
        let text = text.trim();
        if text.is_empty() {
            return Err(HotkeyError::Empty);
        }
        let mut modifiers = Modifiers::default();
        let mut key = None;
        for part in text.split('+').map(str::trim) {
            let lower = part.to_ascii_lowercase();
            if !modifiers.set(&lower) {
                let parsed =
                    parse_key(&lower).ok_or_else(|| HotkeyError::UnknownKey(part.to_owned()))?;
                if key.replace(parsed).is_some() {
                    return Err(HotkeyError::KeyCount);
                }
            }
        }
        let key = key.ok_or(HotkeyError::KeyCount)?;
        let typing_key = matches!(key, Key::Letter(_) | Key::Digit(_) | Key::Numpad(_));
        if typing_key && !(modifiers.ctrl || modifiers.alt || modifiers.win) {
            return Err(HotkeyError::NeedsModifier);
        }
        Ok(Self { modifiers, key })
    }
}

impl Key {
    /// Its Windows virtual-key code with `held` down: a fixed table, so the service's
    /// hotkeys and the overlay's held keys agree on it. No Windows call.
    pub fn virtual_key(self, held: Modifiers) -> u32 {
        match self {
            Key::F(n) => 0x70 + u32::from(n) - 1,
            Key::Letter(c) => c as u32,
            Key::Digit(d) => 0x30 + u32::from(d),
            Key::Numpad(d) => 0x60 + u32::from(d),
            Key::PrintScreen => 0x2c,
            Key::ScrollLock => 0x91,
            Key::Pause if held.ctrl => 0x03, // Break
            Key::Pause => 0x13,
            Key::Insert => 0x2d,
            Key::Delete => 0x2e,
            Key::Home => 0x24,
            Key::End => 0x23,
            Key::PageUp => 0x21,
            Key::PageDown => 0x22,
        }
    }
}

/// Keys held down for as long as something lasts: the overlay
/// takes clicks while they are. Modifiers alone (`Ctrl+Shift`), or a hotkey
/// (`Ctrl+Shift+I`, `F8`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Hold {
    /// Modifiers held.
    pub modifiers: Modifiers,
    /// The key held with them, if any.
    pub key: Option<Key>,
}

impl Hold {
    /// Parses modifiers alone, or a hotkey as [`Hotkey::parse`] does. `None` for
    /// empty text or text that is neither.
    pub fn parse(text: &str) -> Option<Self> {
        if let Some(modifiers) = Modifiers::parse(text) {
            return Some(Self {
                modifiers,
                key: None,
            });
        }
        Hotkey::parse(text).ok().map(|h| Self {
            modifiers: h.modifiers,
            key: Some(h.key),
        })
    }

    /// Canonical text, as [`Hotkey`]'s.
    pub fn text(&self) -> String {
        match self.key {
            Some(key) => Hotkey {
                modifiers: self.modifiers,
                key,
            }
            .to_string(),
            None => self.modifiers.text(),
        }
    }
}

fn parse_key(lower: &str) -> Option<Key> {
    if let Some(n) = lower.strip_prefix('f').and_then(|n| n.parse::<u8>().ok()) {
        return (1..=24).contains(&n).then_some(Key::F(n));
    }
    if let Some(n) = lower
        .strip_prefix("numpad")
        .or_else(|| lower.strip_prefix("num"))
        .and_then(|n| n.parse::<u8>().ok())
    {
        return (n <= 9).then_some(Key::Numpad(n));
    }
    let mut chars = lower.chars();
    if let (Some(c), None) = (chars.next(), chars.next()) {
        if c.is_ascii_lowercase() {
            return Some(Key::Letter(c.to_ascii_uppercase()));
        }
        if let Some(d) = c.to_digit(10) {
            return Some(Key::Digit(d as u8));
        }
    }
    Some(match lower {
        "printscreen" | "prtsc" | "print" => Key::PrintScreen,
        "scrolllock" => Key::ScrollLock,
        "pause" | "break" => Key::Pause,
        "insert" | "ins" => Key::Insert,
        "delete" | "del" => Key::Delete,
        "home" => Key::Home,
        "end" => Key::End,
        "pageup" | "pgup" => Key::PageUp,
        "pagedown" | "pgdn" => Key::PageDown,
        _ => return None,
    })
}

impl fmt::Display for Hotkey {
    /// Canonical text: modifiers in Ctrl, Alt, Shift, Win order.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let m = self.modifiers;
        for (on, name) in [
            (m.ctrl, "Ctrl"),
            (m.alt, "Alt"),
            (m.shift, "Shift"),
            (m.win, "Win"),
        ] {
            if on {
                write!(f, "{name}+")?;
            }
        }
        match self.key {
            Key::F(n) => write!(f, "F{n}"),
            Key::Letter(c) => write!(f, "{c}"),
            Key::Digit(d) => write!(f, "{d}"),
            Key::Numpad(d) => write!(f, "Numpad{d}"),
            Key::PrintScreen => f.write_str("PrintScreen"),
            Key::ScrollLock => f.write_str("ScrollLock"),
            Key::Pause => f.write_str("Pause"),
            Key::Insert => f.write_str("Insert"),
            Key::Delete => f.write_str("Delete"),
            Key::Home => f.write_str("Home"),
            Key::End => f.write_str("End"),
            Key::PageUp => f.write_str("PageUp"),
            Key::PageDown => f.write_str("PageDown"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{Hold, Hotkey, HotkeyError, Key, Modifiers};

    #[test]
    fn a_hold_is_modifiers_alone_or_a_hotkey() {
        let mods = Hold::parse(" shift + ctrl ").expect("modifiers");
        assert_eq!(mods.key, None);
        assert_eq!(mods.text(), "Ctrl+Shift");
        let key = Hold::parse("ctrl+shift+i").expect("a hotkey");
        assert_eq!(key.key, Some(Key::Letter('I')));
        assert_eq!(key.text(), "Ctrl+Shift+I");
        assert_eq!(Hold::parse("F8").and_then(|h| h.key), Some(Key::F(8)));
        assert_eq!(Hold::parse(""), None);
        assert_eq!(Hold::parse("Ctrl+Nope"), None);
        // A bare letter would be held while typing in the game.
        assert_eq!(Hold::parse("Q"), None);
        let none = Modifiers::default();
        assert_eq!(Key::F(8).virtual_key(none), 0x77);
        assert_eq!(Key::Letter('I').virtual_key(none), 0x49);
        // With Ctrl, that key is Break: another code.
        let code = |text| {
            let hotkey = Hotkey::parse(text).unwrap();
            hotkey.key.virtual_key(hotkey.modifiers)
        };
        assert_eq!(code("Pause"), 0x13);
        assert_eq!(code("Alt+Pause"), 0x13);
        assert_eq!(code("Ctrl+Pause"), 0x03);
        assert_eq!(code("Ctrl+Shift+Pause"), 0x03);
    }

    #[test]
    fn parses_and_prints_canonically() {
        let hotkey = Hotkey::parse(" shift + alt+f10 ").unwrap();
        assert_eq!(hotkey.key, Key::F(10));
        assert!(hotkey.modifiers.alt && hotkey.modifiers.shift);
        assert_eq!(hotkey.to_string(), "Alt+Shift+F10");
        assert_eq!(
            Hotkey::parse("Ctrl+Alt+s").unwrap().to_string(),
            "Ctrl+Alt+S"
        );
        assert_eq!(Hotkey::parse("F9").unwrap().to_string(), "F9");
        assert_eq!(Hotkey::parse("Win+Num5").unwrap().key, Key::Numpad(5));
    }

    #[test]
    fn rejects_what_would_misfire() {
        assert_eq!(Hotkey::parse(""), Err(HotkeyError::Empty));
        assert_eq!(Hotkey::parse("Alt+Shift"), Err(HotkeyError::KeyCount));
        assert_eq!(Hotkey::parse("Alt+A+B"), Err(HotkeyError::KeyCount));
        assert_eq!(Hotkey::parse("Shift+S"), Err(HotkeyError::NeedsModifier));
        assert!(matches!(
            Hotkey::parse("Alt+F25"),
            Err(HotkeyError::UnknownKey(_))
        ));
        assert!(matches!(
            Hotkey::parse("Hyper+X"),
            Err(HotkeyError::UnknownKey(_))
        ));
    }

    #[test]
    fn default_hotkeys_parse() {
        let defaults = crate::config::Hotkeys::default();
        for text in [&defaults.save, &defaults.save_secondary, &defaults.retarget] {
            Hotkey::parse(text).unwrap();
        }
    }
}
