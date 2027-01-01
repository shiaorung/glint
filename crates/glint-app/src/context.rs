//! Right-click menus: what can be done to the thing under the
//! pointer, in glass at the pointer. Each entry is an action the window already
//! has, a control's press or a key, so a menu adds no behavior of its own and
//! every entry also has a place outside it. Smart Scale's alone holds more than its
//! button does: the shapes besides 16:9. Placed and drawn here, pure.
//!
//! A menu appears and goes at once ("Menu or popover"): opening plays
//! the select cue; Escape, a scroll, another place or a press outside closes it.

use std::borrow::Cow;

use glint_core::clock::Timestamp;
use glint_core::tokens::Tokens;
use glint_ui::icons::Icon;
use glint_ui::scene::{Ink, Rect, Surface};
use glint_ui::text::Weight;

use crate::app::{App, Key, Mods};
use crate::view::{Painter, Target};

/// What an entry does: a press on one of the window's own controls, or a key.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Does {
    /// As a press on this control.
    Press(Target),
    /// As this key, with these held.
    Key(Key, Mods),
}

/// One line of a menu: a glyph and its one-word name, or what it names (a game).
#[derive(Clone, Debug, PartialEq)]
pub struct Entry {
    /// Its glyph.
    pub icon: Icon,
    /// Its name: a verb from `strings`, or the name of what it adds.
    pub label: Cow<'static, str>,
    /// What choosing it does.
    pub does: Does,
    /// What it turns on is on now (a star given, a source hidden or locked): it
    /// carries a check, as a menu's set entry does.
    pub on: bool,
}

impl Entry {
    /// An entry that presses `target`.
    pub fn press(icon: Icon, label: &'static str, target: Target) -> Self {
        Self::named(icon, Cow::Borrowed(label), target)
    }

    /// An entry that presses `target`, under a name made at the time (a game's).
    pub fn named(icon: Icon, label: Cow<'static, str>, target: Target) -> Self {
        Self {
            icon,
            label,
            does: Does::Press(target),
            on: false,
        }
    }

    /// An entry that presses `key` with `mods` held.
    pub fn key(icon: Icon, label: &'static str, key: Key, mods: Mods) -> Self {
        Self {
            icon,
            label: Cow::Borrowed(label),
            does: Does::Key(key, mods),
            on: false,
        }
    }

    /// The same entry, marked when `on`.
    pub fn on(self, on: bool) -> Self {
        Self { on, ..self }
    }
}

/// A right-click's menu, open.
#[derive(Clone, Debug, PartialEq)]
pub struct Context {
    /// Where it opened, logical px: the pointer, or the middle of what the
    /// keyboard opened it on.
    pub at: (f64, f64),
    /// Its entries, top to bottom.
    pub entries: Vec<Entry>,
    /// The entry the keyboard or the pointer is on.
    pub lit: Option<usize>,
    /// The clip a card's menu is for: its entries follow it wherever a save, a
    /// delete or an undo moves its card among the entries.
    pub clip: Option<String>,
    /// The programs a game list's menu offers, in its entries' order: a choice
    /// adds the one it showed, whatever the games seen have become since.
    pub offered: Vec<String>,
}

impl Context {
    /// Its entries on card `i`, where its clip is now.
    pub fn to_card(&mut self, i: usize) {
        for entry in &mut self.entries {
            if let Does::Press(target) = entry.does {
                entry.does = Does::Press(target.for_card(i));
            }
        }
    }

    /// The keyboard a step down the menu (or up), round from one end to the other;
    /// from none, the first (or the last).
    pub fn walk(&mut self, down: bool) {
        let n = self.entries.len();
        if n == 0 {
            return;
        }
        self.lit = Some(match (self.lit, down) {
            (None, true) => 0,
            (None, false) => n - 1,
            (Some(i), true) => (i + 1) % n,
            (Some(i), false) => (i + n - 1) % n,
        });
    }
}

/// A menu, placed: its glass and a line per entry.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ContextLayout {
    /// Its glass.
    pub rect: Rect,
    /// Each entry's line, top to bottom.
    pub items: Vec<Rect>,
}

/// `menu`'s place in a window of `size`: its top left corner at the pointer, as
/// Windows places one; moved left of it, or up, where it would leave the window,
/// and never closer to an edge than `space.sm`.
pub fn layout(menu: &Context, size: (f64, f64), tokens: &Tokens) -> ContextLayout {
    let (t, s) = (&tokens.layout, &tokens.space);
    let n = menu.entries.len() as f64;
    let (w, h) = (t.menu, n * t.row + 2.0 * s.xs);
    let (x, y) = menu.at;
    let x = if x + w <= size.0 - s.sm { x } else { x - w };
    let y = if y + h <= size.1 - s.sm { y } else { y - h };
    let fit = |v: f64, len: f64, room: f64| v.min(room - s.sm - len).max(s.sm);
    let rect = Rect::new(fit(x, w, size.0), fit(y, h, size.1), w, h);
    let items = (0..menu.entries.len())
        .map(|i| {
            Rect::new(
                rect.x + s.xs,
                rect.y + s.xs + i as f64 * t.row,
                (rect.w - 2.0 * s.xs).max(0.0),
                t.row,
            )
        })
        .collect();
    ContextLayout { rect, items }
}

/// The menu over everything: each entry's glyph and name, the one lit filled, a
/// set one checked.
pub(crate) fn draw(
    p: &mut Painter<'_>,
    app: &App,
    menu: &Context,
    l: &ContextLayout,
    now: Timestamp,
) {
    let tokens = p.tokens;
    let (t, s) = (&tokens.layout, &tokens.space);
    p.glass_item("context", l.rect, tokens.shape.radius_lg, Surface::Menu);
    for (i, (r, entry)) in l.items.iter().zip(&menu.entries).enumerate() {
        let lit = menu.lit == Some(i);
        let light = app.line_light(Target::Entry(i), now);
        if light > 0.0 {
            p.fill(
                "context lit",
                *r,
                tokens.shape.radius_sm,
                Ink::Fill,
                tokens.look.hover * light,
            );
        }
        let ink = if lit { Ink::Primary } else { Ink::Secondary };
        p.icon(
            "context icon",
            entry.icon,
            (r.x + t.row / 2.0, r.y + r.h / 2.0),
            ink,
            1.0,
        );
        p.text_within(
            "context entry",
            &entry.label,
            tokens.type_.body,
            Weight::Regular,
            r.x + t.row + s.xs,
            r.y + r.h / 2.0,
            (r.w - 2.0 * t.row - s.xs).max(0.0),
            Ink::Primary,
            1.0,
        );
        if entry.on {
            p.icon(
                "context set",
                Icon::Check,
                (r.x + r.w - t.row / 2.0, r.y + r.h / 2.0),
                Ink::Accent,
                1.0,
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn menu(n: usize, at: (f64, f64)) -> Context {
        Context {
            at,
            entries: (0..n)
                .map(|_| Entry::press(Icon::Star, "x", Target::None))
                .collect(),
            lit: None,
            clip: None,
            offered: Vec::new(),
        }
    }

    #[test]
    fn a_menu_opens_at_the_pointer_and_stays_in_the_window() {
        let tokens = Tokens::builtin();
        let (t, s) = (&tokens.layout, &tokens.space);
        let size = (800.0, 600.0);
        let l = layout(&menu(3, (100.0, 120.0)), size, &tokens);
        assert_eq!(
            (l.rect.x, l.rect.y),
            (100.0, 120.0),
            "its corner at the hand"
        );
        assert_eq!(l.rect.w, t.menu);
        assert_eq!(l.items.len(), 3);
        assert_eq!(l.items[1].y, l.rect.y + s.xs + t.row);
        // Near the right and the foot it opens to the left and up.
        let corner = layout(&menu(3, (790.0, 590.0)), size, &tokens);
        assert_eq!(corner.rect.x + corner.rect.w, 790.0);
        assert_eq!(corner.rect.y + corner.rect.h, 590.0);
        // Too tall to fit either way, it keeps the margin.
        let tall = layout(&menu(30, (400.0, 300.0)), size, &tokens);
        assert_eq!(tall.rect.y, s.sm);
    }

    #[test]
    fn the_keyboard_walks_round_the_menu() {
        let mut m = menu(3, (0.0, 0.0));
        m.walk(true);
        assert_eq!(m.lit, Some(0));
        m.walk(false);
        assert_eq!(m.lit, Some(2), "up from the first is the last");
        m.walk(true);
        assert_eq!(m.lit, Some(0));
        let mut up = menu(3, (0.0, 0.0));
        up.walk(false);
        assert_eq!(up.lit, Some(2));
    }
}
