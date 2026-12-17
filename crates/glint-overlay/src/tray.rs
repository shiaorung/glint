//! The tray's menu: a right-click on Glint's tray icon opens
//! Glint's own menu, in the overlay's light rather than Windows' grey: Open, Clips,
//! Pause or Resume, and Quit. Clips opens a flyout beside it: the clips in Glint, or
//! their folder in File Explorer. Pure: where it opened, the hand, the keys and the
//! time go in; what was chosen, the select cue and the items to draw come out. The
//! window (`tray_window`) shows it.
//!
//! - **It comes and goes as every menu does** ("Menu or popover"): it
//!   grows out of where the hand opened it from `motion.touch.open_from` of its size
//!   on `open_spring`, fading in; a choice, Escape or a press elsewhere closes it at once in the state, and it goes
//!   back the way it came on `motion.presence.leave_spring`, taking no input. The
//!   flyout grows out of Clips' side the same way, and goes with the menu.
//! - **The hand:** an entry under it lifts toward it and its wash comes in on
//!   `motion.touch.spring`; pressed, it gives. Resting on Clips for `tray.flyout_beats` opens the flyout and resting on
//!   another entry as long closes it, so a hand crossing toward the flyout never
//!   shuts it; a press on Clips opens it at once.
//! - **The keys:** Up and Down walk the entries round, Right or Enter on Clips opens
//!   the flyout on its first entry (Left or Escape goes back to Clips), Enter
//!   chooses, Escape closes.
//! - **Always the night's colors,** as the overlay is: it opens over the taskbar
//!   whatever the theme, with nothing behind it for glass to read, so its panels are
//!   the overlay's quiet plates: the night's navy, flat, one even
//!   hairline, no shadow, glow or gloss. Glint's star marks Glint, in the same ink
//!   as every other glyph.

use glint_core::clock::Timestamp;
use glint_core::tokens::{Theme, Tokens};
use glint_ui::icons::{self, Icon};
use glint_ui::motion::presence::{self, Level, Way};
use glint_ui::motion::{Rest, Spring};
use glint_ui::scene::{Ink, Item, Light, Rect, Scene, Tone};
use glint_ui::sheet::raster::ink;
use glint_ui::strings;
use glint_ui::text::{Fonts, TextRun, Weight};

use crate::board::picture_at;

/// What the menu offers.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Choice {
    /// Glint, as it was.
    Open,
    /// Glint, on Clips.
    ClipsInGlint,
    /// The clip folder, in File Explorer.
    ClipsInExplorer,
    /// Stop capturing.
    Pause,
    /// Capture again.
    Resume,
    /// Stop Glint.
    Quit,
}

/// What the menu tells its window.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Out {
    /// Something was chosen: do it now. The menu is on its way out.
    Chose(Choice),
    /// The flyout opened at a press or a key: the select cue. A hand resting on
    /// Clips opens it in silence, as hover never sounds.
    Opened,
}

/// A key the menu answers.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Key {
    /// Up a step, round from the first to the last.
    Up,
    /// Down a step, round from the last to the first.
    Down,
    /// Out of the flyout, back to Clips.
    Left,
    /// Into Clips' flyout.
    Right,
    /// Choose the entry the keys are on.
    Enter,
    /// Close the flyout, or the menu.
    Escape,
}

/// An entry's glyph.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Glyph {
    /// One of Glint's icons, in the text's ink.
    Icon(Icon),
    /// Glint's star: Glint itself.
    Glint,
}

/// What choosing an entry does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Does {
    Choose(Choice),
    /// Opens the flyout (Clips).
    Flyout,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Entry {
    glyph: Glyph,
    label: &'static str,
    does: Does,
}

/// Clips' place in the menu.
const CLIPS: usize = 1;
/// Quit's: a hairline stands before it.
const QUIT: usize = 3;
/// Entries in the menu and in the flyout.
const MENU_LEN: usize = 4;
const FLYOUT_LEN: usize = 2;

/// The menu's entries, top to bottom: Pause, or Resume while paused.
fn menu_entries(paused: bool) -> [Entry; MENU_LEN] {
    let (glyph, label, choice) = if paused {
        (Icon::Play, strings::TRAY_RESUME, Choice::Resume)
    } else {
        (Icon::Pause, strings::TRAY_PAUSE, Choice::Pause)
    };
    [
        Entry {
            glyph: Glyph::Glint,
            label: strings::TRAY_OPEN,
            does: Does::Choose(Choice::Open),
        },
        Entry {
            glyph: Glyph::Icon(Icon::Clips),
            label: strings::TRAY_CLIPS,
            does: Does::Flyout,
        },
        Entry {
            glyph: Glyph::Icon(glyph),
            label,
            does: Does::Choose(choice),
        },
        Entry {
            glyph: Glyph::Icon(Icon::Power),
            label: strings::TRAY_QUIT,
            does: Does::Choose(Choice::Quit),
        },
    ]
}

/// The flyout's entries: where the clips are seen.
const FLYOUT: [Entry; FLYOUT_LEN] = [
    Entry {
        glyph: Glyph::Glint,
        label: strings::APP_NAME,
        does: Does::Choose(Choice::ClipsInGlint),
    },
    Entry {
        glyph: Glyph::Icon(Icon::Folder),
        label: strings::TRAY_EXPLORER,
        does: Does::Choose(Choice::ClipsInExplorer),
    },
];

/// Which panel.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Panel {
    Menu,
    Flyout,
}

/// An entry: its panel and its place there.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Spot(Panel, usize);

impl Spot {
    /// Its slot among every entry's wash and words: the menu's, then the flyout's.
    fn slot(self) -> usize {
        match self.0 {
            Panel::Menu => self.1,
            Panel::Flyout => MENU_LEN + self.1,
        }
    }
}

/// Where the menu stands on its display.
#[derive(Clone, Debug, PartialEq)]
pub struct Placed {
    /// The window round both panels: left, top, width and height, physical px on
    /// the desktop.
    pub window: [i32; 4],
    /// Physical px per logical px.
    pub scale: f64,
    /// Where the hand opened it, logical px in the window.
    at: (f64, f64),
    /// The menu's panel, logical px in the window.
    menu: Rect,
    /// The flyout's.
    flyout: Rect,
    /// Each of the menu's entries.
    rows: [Rect; MENU_LEN],
    /// Each of the flyout's.
    flyout_rows: [Rect; FLYOUT_LEN],
    /// The hairline before Quit.
    hairline: Rect,
}

impl Placed {
    /// The middle of the menu's entry `i` (top to bottom), logical px in the window.
    pub fn menu_entry(&self, i: usize) -> Option<(f64, f64)> {
        self.rows.get(i).map(Rect::center)
    }

    /// The middle of the flyout's entry `i`.
    pub fn flyout_entry(&self, i: usize) -> Option<(f64, f64)> {
        self.flyout_rows.get(i).map(Rect::center)
    }
}

/// The menu opened by a hand at `anchor` (physical px) on a display whose work area
/// is `work` (left, top, right and bottom, physical px) at `scale`: its corner at
/// the hand as Windows places a tray's menu, opening up and to the right, or left
/// where the display ends, kept `space.sm` inside the work area and so off the
/// taskbar. The flyout stands beside it on the side it opened toward where there is
/// room, else the other, its first entry level with Clips.
pub fn place(anchor: (i32, i32), work: [i32; 4], scale: f64, tokens: &Tokens) -> Placed {
    let (s, l) = (&tokens.space, &tokens.layout);
    let k = scale.max(0.5);
    let logical = |v: i32| f64::from(v) / k;
    let (ax, ay) = (logical(anchor.0), logical(anchor.1));
    let [left, top, right, bottom] = work.map(logical);
    let (left, top, right, bottom) = (left + s.sm, top + s.sm, right - s.sm, bottom - s.sm);
    let (pad, w) = (s.xs, l.menu);
    let h = 2.0 * pad + MENU_LEN as f64 * l.row + s.sm;
    let fh = 2.0 * pad + FLYOUT_LEN as f64 * l.row;
    let fit = |v: f64, len: f64, lo: f64, hi: f64| v.min(hi - len).max(lo);
    let x = fit(if ax + w <= right { ax } else { ax - w }, w, left, right);
    let y = fit(if ay - h >= top { ay - h } else { ay }, h, top, bottom);
    let menu = Rect::new(x, y, w, h);
    let row = |panel: Rect, i: usize, below: f64| {
        Rect::new(
            panel.x + pad,
            panel.y + pad + i as f64 * l.row + below,
            w - 2.0 * pad,
            l.row,
        )
    };
    let rows: [Rect; MENU_LEN] =
        std::array::from_fn(|i| row(menu, i, if i >= QUIT { s.sm } else { 0.0 }));
    let rightward = x + w / 2.0 >= ax;
    let room_right = x + 2.0 * w + s.xs <= right;
    let room_left = x - w - s.xs >= left;
    let fx = if (rightward && room_right) || !room_left {
        x + w + s.xs
    } else {
        x - w - s.xs
    };
    let flyout = Rect::new(fx, fit(rows[CLIPS].y - pad, fh, top, bottom), w, fh);
    let flyout_rows: [Rect; FLYOUT_LEN] = std::array::from_fn(|i| row(flyout, i, 0.0));
    let hairline = Rect::new(
        x + pad + s.sm,
        rows[QUIT].y - s.sm / 2.0 - 0.5,
        w - 2.0 * (pad + s.sm),
        1.0,
    );
    // The window: both panels, and nothing round them, since a plate casts no
    // shadow.
    let (x0, y0) = (menu.x.min(flyout.x), menu.y.min(flyout.y));
    let x1 = (menu.x + w).max(flyout.x + w);
    let y1 = (menu.y + h).max(flyout.y + fh);
    let corner = ((x0 * k).floor(), (y0 * k).floor());
    let window = [
        corner.0 as i32,
        corner.1 as i32,
        ((x1 * k).ceil() - corner.0) as i32,
        ((y1 * k).ceil() - corner.1) as i32,
    ];
    // From the desktop's logical px to the window's.
    let (dx, dy) = (corner.0 / k, corner.1 / k);
    let inside = |r: Rect| Rect::new(r.x - dx, r.y - dy, r.w, r.h);
    Placed {
        window,
        scale: k,
        at: (ax - dx, ay - dy),
        menu: inside(menu),
        flyout: inside(flyout),
        rows: rows.map(inside),
        flyout_rows: flyout_rows.map(inside),
        hairline: inside(hairline),
    }
}

/// The tray's menu, open or on its way out.
#[derive(Clone, Debug)]
pub struct Menu {
    placed: Placed,
    entries: [Entry; MENU_LEN],
    /// Each entry's words, shaped for the scale: the menu's, then the flyout's.
    runs: Vec<TextRun>,
    reduced: bool,
    /// The menu, both ways.
    shown: Level,
    /// The flyout, once opened, both ways.
    flyout: Option<Level>,
    /// The entry the keys or the hand is on.
    lit: Option<Spot>,
    /// The entry a press is on, and how far it has given (0 to 1).
    pressed: Option<Spot>,
    give: Spring,
    /// A hand at rest: when the flyout opens (`true`) or closes for it.
    pending: Option<(Timestamp, bool)>,
    /// Each entry's wash, 0 to 1, by slot.
    washes: Vec<Spring>,
}

impl Menu {
    /// Opened at `now` where `placed` says, with Pause or Resume as `paused` says;
    /// its words shaped with `fonts` once, at the window's scale.
    pub fn open(
        placed: Placed,
        paused: bool,
        reduced: bool,
        now: Timestamp,
        tokens: &Tokens,
        fonts: &mut Fonts,
    ) -> Self {
        let entries = menu_entries(paused);
        let (size, line) = (tokens.type_.body as f32, tokens.type_.line as f32);
        let runs = entries
            .iter()
            .chain(FLYOUT.iter())
            .map(|e| fonts.layout(e.label, size, Weight::Regular, line, placed.scale as f32))
            .collect();
        let touch = tokens.spring(tokens.motion.touch.spring);
        Self {
            placed,
            entries,
            runs,
            reduced,
            shown: Level::coming(now, tokens.spring(tokens.motion.touch.open_spring)),
            flyout: None,
            lit: None,
            pressed: None,
            give: Spring::new(touch, Rest::UNIT, 0.0),
            pending: None,
            washes: (0..MENU_LEN + FLYOUT_LEN)
                .map(|_| Spring::new(touch, Rest::UNIT, 0.0))
                .collect(),
        }
    }

    /// Where it stands.
    pub fn placed(&self) -> &Placed {
        &self.placed
    }

    /// Whether it is on its way out: it takes no input.
    pub fn leaving(&self) -> bool {
        !self.shown.shown()
    }

    /// Whether it has gone at `now`: the window can go.
    pub fn gone(&self, now: Timestamp) -> bool {
        self.shown.gone(now)
    }

    /// Whether anything moves at `now`, so another frame is wanted.
    pub fn moving(&self, now: Timestamp) -> bool {
        if self.gone(now) {
            return false;
        }
        self.shown.moving(now)
            || self.flyout.is_some_and(|f| f.moving(now))
            || !self.give.is_settled(now)
            || self.washes.iter().any(|w| !w.is_settled(now))
    }

    /// When [`Menu::tick`] has something to do: a hand at rest opening or closing
    /// the flyout.
    pub fn due(&self) -> Option<Timestamp> {
        self.pending.map(|(at, _)| at)
    }

    /// What is due at `now`.
    pub fn tick(&mut self, now: Timestamp, tokens: &Tokens) {
        if let Some((at, open)) = self.pending
            && now >= at
        {
            self.pending = None;
            if open {
                self.open_flyout(now, tokens, false);
            } else {
                self.close_flyout(now, tokens);
            }
            self.settle(now);
        }
    }

    /// The hand moved to `at`, logical px in the window, or left it (`None`).
    pub fn point(&mut self, at: Option<(f64, f64)>, now: Timestamp, tokens: &Tokens) {
        if self.leaving() {
            return;
        }
        let spot = at.and_then(|p| self.spot(p));
        self.lit = spot;
        let open = self.flyout_open();
        let rest = now + tokens.beats(tokens.tray.flyout_beats);
        let wait = |want: bool, pending: Option<(Timestamp, bool)>| {
            Some(pending.filter(|(_, p)| *p == want).unwrap_or((rest, want)))
        };
        self.pending = match spot {
            Some(Spot(Panel::Menu, CLIPS)) if !open => wait(true, self.pending),
            Some(Spot(Panel::Menu, i)) if open && i != CLIPS => wait(false, self.pending),
            _ => None,
        };
        self.settle(now);
    }

    /// A button went down at `at`.
    pub fn press(&mut self, at: (f64, f64), now: Timestamp) {
        if self.leaving() {
            return;
        }
        self.pressed = self.spot(at);
        if self.pressed.is_some() {
            self.give.retarget(now, 1.0);
        }
    }

    /// A button came up at `at`: an entry chosen, Clips' flyout opened, or, off
    /// the menu, it closes.
    pub fn release(&mut self, at: (f64, f64), now: Timestamp, tokens: &Tokens) -> Option<Out> {
        if self.leaving() {
            return None;
        }
        self.give.retarget(now, 0.0);
        let out = match self.spot(at) {
            Some(spot) => self.act(spot, now, tokens, false),
            None if !self.on_panel(at) => {
                self.close(now, tokens);
                None
            }
            None => None,
        };
        self.settle(now);
        out
    }

    /// A key went down.
    pub fn key(&mut self, key: Key, now: Timestamp, tokens: &Tokens) -> Option<Out> {
        if self.leaving() {
            return None;
        }
        let open = self.flyout_open();
        let in_flyout = open && matches!(self.lit, Some(Spot(Panel::Flyout, _)));
        let out = match key {
            Key::Up | Key::Down => {
                let (panel, n) = if in_flyout {
                    (Panel::Flyout, FLYOUT_LEN)
                } else {
                    (Panel::Menu, MENU_LEN)
                };
                let down = key == Key::Down;
                let i = match self.lit {
                    Some(Spot(p, i)) if p == panel && down => (i + 1) % n,
                    Some(Spot(p, i)) if p == panel => (i + n - 1) % n,
                    _ if down => 0,
                    _ => n - 1,
                };
                if open && !in_flyout && i != CLIPS {
                    self.close_flyout(now, tokens);
                }
                self.lit = Some(Spot(panel, i));
                None
            }
            Key::Right | Key::Enter if self.lit == Some(Spot(Panel::Menu, CLIPS)) => {
                self.act(Spot(Panel::Menu, CLIPS), now, tokens, true)
            }
            Key::Left | Key::Escape if open => {
                self.close_flyout(now, tokens);
                self.lit = Some(Spot(Panel::Menu, CLIPS));
                None
            }
            Key::Escape => {
                self.close(now, tokens);
                None
            }
            Key::Enter => self.lit.and_then(|spot| self.act(spot, now, tokens, true)),
            Key::Left | Key::Right => None,
        };
        self.settle(now);
        out
    }

    /// It goes at `now`: another window took over, or a press fell outside it.
    pub fn close(&mut self, now: Timestamp, tokens: &Tokens) {
        let leave = tokens.spring(tokens.motion.presence.leave_spring);
        self.shown.hide(now, leave);
        if let Some(f) = self.flyout.as_mut() {
            f.hide(now, leave);
        }
        self.pending = None;
    }

    /// `spot` chosen: from the keys, or the hand.
    fn act(&mut self, spot: Spot, now: Timestamp, tokens: &Tokens, keys: bool) -> Option<Out> {
        match self.entry(spot).does {
            Does::Flyout => {
                let opened = self.open_flyout(now, tokens, keys);
                if keys {
                    self.lit = Some(Spot(Panel::Flyout, 0));
                }
                opened.then_some(Out::Opened)
            }
            Does::Choose(choice) => {
                self.close(now, tokens);
                Some(Out::Chose(choice))
            }
        }
    }

    /// Opens the flyout from Clips (from where it is, on its way out); false when
    /// it is open already.
    fn open_flyout(&mut self, now: Timestamp, tokens: &Tokens, keys: bool) -> bool {
        self.pending = None;
        let m = &tokens.motion;
        let spring = tokens.spring(if keys {
            m.presence.keyboard_spring
        } else {
            m.touch.open_spring
        });
        match self.flyout.as_mut() {
            Some(f) if f.shown() => return false,
            Some(f) => f.show(now, spring),
            None => self.flyout = Some(Level::coming(now, spring)),
        }
        true
    }

    fn close_flyout(&mut self, now: Timestamp, tokens: &Tokens) {
        self.pending = None;
        if let Some(f) = self.flyout.as_mut() {
            f.hide(now, tokens.spring(tokens.motion.presence.leave_spring));
        }
    }

    fn flyout_open(&self) -> bool {
        self.flyout.is_some_and(|f| f.shown())
    }

    /// Each wash toward what it shows now: the entry lit, and Clips while its
    /// flyout is open.
    fn settle(&mut self, now: Timestamp) {
        let open = self.flyout_open();
        let lit = self.lit;
        for (slot, wash) in self.washes.iter_mut().enumerate() {
            let on = lit.is_some_and(|s| s.slot() == slot) || (open && slot == CLIPS);
            let target = if on { 1.0 } else { 0.0 };
            if wash.target() != target {
                wash.retarget(now, target);
            }
        }
    }

    fn entry(&self, Spot(panel, i): Spot) -> Entry {
        match panel {
            Panel::Menu => self.entries[i],
            Panel::Flyout => FLYOUT[i],
        }
    }

    /// The entry at `p`, of the menu or of the open flyout.
    fn spot(&self, p: (f64, f64)) -> Option<Spot> {
        let at = |rows: &[Rect], panel: Panel| {
            rows.iter()
                .position(|r| inside(r, p))
                .map(|i| Spot(panel, i))
        };
        let flyout = if self.flyout_open() {
            at(&self.placed.flyout_rows, Panel::Flyout)
        } else {
            None
        };
        flyout.or_else(|| at(&self.placed.rows, Panel::Menu))
    }

    /// Whether `p` is on the menu's panel or the open flyout's.
    fn on_panel(&self, p: (f64, f64)) -> bool {
        inside(&self.placed.menu, p) || (self.flyout_open() && inside(&self.placed.flyout, p))
    }

    /// Everything to draw at `now`, logical px in the window.
    pub fn scene(&self, now: Timestamp, tokens: &Tokens) -> Scene {
        let p = &self.placed;
        let from = tokens.motion.touch.open_from;
        let mut items = self.panel(Panel::Menu, now, tokens);
        presence::draw(
            &mut items,
            self.shown.value(now),
            Way::From { point: p.at, from },
            self.reduced,
        );
        if let Some(level) = self.flyout.filter(|f| f.value(now) > 0.0) {
            let clips = p.rows[CLIPS];
            let side = if p.flyout.x > p.menu.x {
                p.menu.x + p.menu.w
            } else {
                p.menu.x
            };
            let mut flyout = self.panel(Panel::Flyout, now, tokens);
            presence::draw(
                &mut flyout,
                level.value(now),
                Way::From {
                    point: (side, clips.y + clips.h / 2.0),
                    from,
                },
                self.reduced,
            );
            items.extend(flyout);
        }
        let [_, _, w, h] = p.window;
        Scene::new(f64::from(w) / p.scale, f64::from(h) / p.scale, items)
    }

    /// One panel: the overlay's quiet plate, its entries and, in the menu, the
    /// hairline.
    fn panel(&self, panel: Panel, now: Timestamp, tokens: &Tokens) -> Vec<Item> {
        let p = &self.placed;
        let (rect, rows): (Rect, &[Rect]) = match panel {
            Panel::Menu => (p.menu, &p.rows),
            Panel::Flyout => (p.flyout, &p.flyout_rows),
        };
        let mut items = vec![Item::Light {
            id: "tray plate",
            light: Light::Plate {
                rect,
                radius: tokens.shape.radius_lg,
                scale: 1.0,
                body: 1.0,
                edge: 1.0,
                toned: 0.0,
                brightness: 1.0,
                tone: Tone::Accent,
                glint: None,
            },
            opacity: 1.0,
        }];
        if panel == Panel::Menu {
            items.push(Item::Fill {
                id: "tray hairline",
                rect: p.hairline,
                radius: 0.0,
                ink: Ink::Line,
                opacity: 1.0,
                stroke: 0.0,
                turn: None,
            });
        }
        for (i, row) in rows.iter().enumerate() {
            items.extend(self.row(Spot(panel, i), *row, now, tokens));
        }
        items
    }

    /// One entry: its wash, glyph and words, and Clips' chevron, lifted toward the
    /// hand by its wash and given by a press.
    fn row(&self, spot: Spot, r: Rect, now: Timestamp, tokens: &Tokens) -> Vec<Item> {
        let (l, t) = (&tokens.layout, &tokens.motion.touch);
        let wash = self.washes[spot.slot()];
        let shown = wash.value(now).clamp(0.0, 1.0);
        // What sits on the ground changes at once ("A choice chosen").
        let ink_of = if wash.target() > 0.5 {
            Ink::Primary
        } else {
            Ink::Secondary
        };
        let entry = self.entry(spot);
        let scale = self.placed.scale;
        let mid = r.y + r.h / 2.0;
        let mut items = Vec::new();
        if shown > 0.0 {
            items.push(Item::Fill {
                id: "tray wash",
                rect: r,
                radius: tokens.shape.radius_sm,
                ink: Ink::Fill,
                opacity: tokens.look.hover * shown,
                stroke: 0.0,
                turn: None,
            });
        }
        let px = (l.icon * scale).round() as u32;
        let rgba = |which: Ink| {
            let (c, a) = ink(tokens, Theme::Dark, which);
            [c.r, c.g, c.b, (a.clamp(0.0, 1.0) * 255.0).round() as u8]
        };
        let glyph = match entry.glyph {
            Glyph::Icon(icon) => icons::picture(icon, px, rgba(ink_of)),
            Glyph::Glint => glint_ui::identity::glint_picture(px, rgba(ink_of)),
        };
        if let Some(picture) = glyph {
            items.push(picture_at(
                "tray glyph",
                picture,
                ((r.x + l.row / 2.0, mid), l.icon),
                1.0,
            ));
        }
        let run = self.runs[spot.slot()].clone();
        items.push(Item::Text {
            id: "tray words",
            x: r.x + l.row + tokens.space.xs,
            y: mid - f64::from(run.height) / 2.0,
            run,
            ink: Ink::Primary,
            opacity: 1.0,
        });
        if entry.does == Does::Flyout
            && let Some(picture) = icons::picture(Icon::Right, px, rgba(Ink::Secondary))
        {
            items.push(picture_at(
                "tray chevron",
                picture,
                ((r.x + r.w - l.row / 2.0, mid), l.icon),
                1.0,
            ));
        }
        let gives = self.pressed == Some(spot);
        let lift = t.lift.min(t.lift_px / r.w) * shown;
        let press = if gives {
            t.press.min(t.press_px / r.w) * self.give.value(now).clamp(0.0, 1.0)
        } else {
            0.0
        };
        let k = (1.0 + lift) * (1.0 - press);
        if k != 1.0 {
            for item in &mut items {
                item.scale_about(r.center(), k);
            }
        }
        items
    }
}

fn inside(r: &Rect, (x, y): (f64, f64)) -> bool {
    x >= r.x && x < r.x + r.w && y >= r.y && y < r.y + r.h
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ms(n: u64) -> Timestamp {
        Timestamp::from_nanos(n * 1_000_000)
    }

    /// A 2560 by 1440 display with the taskbar along its foot (48 px).
    const WORK: [i32; 4] = [0, 0, 2560, 1392];

    fn menu(anchor: (i32, i32), paused: bool) -> (Menu, Tokens) {
        let tokens = Tokens::builtin();
        let placed = place(anchor, WORK, 1.0, &tokens);
        let mut fonts = Fonts::embedded();
        let menu = Menu::open(placed, paused, false, ms(0), &tokens, &mut fonts);
        (menu, tokens)
    }

    fn middle(r: Rect) -> (f64, f64) {
        r.center()
    }

    #[test]
    fn it_opens_over_the_taskbar_at_the_hand_and_its_flyout_where_there_is_room() {
        let tokens = Tokens::builtin();
        let s = &tokens.space;
        // Near the right edge, on the taskbar: it opens up and left of the hand,
        // above the taskbar, and its flyout further left.
        let p = place((2400, 1420), WORK, 1.0, &tokens);
        let [wx, wy, ..] = p.window;
        let desk = |r: Rect| (r.x + f64::from(wx), r.y + f64::from(wy), r.w, r.h);
        let (mx, my, mw, mh) = desk(p.menu);
        assert!((mx + mw - 2400.0).abs() < 1.0, "its right edge at the hand");
        assert!(
            (my + mh - (1392.0 - s.sm)).abs() < 1.0,
            "just above the taskbar"
        );
        let (fx, ..) = desk(p.flyout);
        assert!(fx < mx, "the flyout opens left, where there is room");
        assert!(
            (p.flyout_rows[0].y - p.rows[CLIPS].y).abs() < 1e-9,
            "its first entry level with Clips"
        );
        // Near the left edge it opens right, and so does its flyout.
        let q = place((100, 1420), WORK, 1.0, &tokens);
        assert!(q.flyout.x > q.menu.x);
        // At 150 % the window is half as large again.
        let big = place((2400, 1420), WORK, 1.5, &tokens);
        assert!((f64::from(big.window[2]) / f64::from(p.window[2]) - 1.5).abs() < 0.02);
    }

    #[test]
    fn it_grows_in_and_goes_on_a_choice_taking_no_more_input() {
        let (mut m, tokens) = menu((2400, 1420), false);
        assert!(m.moving(ms(0)));
        assert!(!m.moving(ms(1000)), "settled");
        let open = m.placed().rows[0];
        assert_eq!(
            m.release(middle(open), ms(1000), &tokens),
            Some(Out::Chose(Choice::Open))
        );
        assert!(m.leaving());
        assert_eq!(
            m.release(middle(m.placed().rows[QUIT]), ms(1010), &tokens),
            None,
            "on its way out it takes no input"
        );
        assert!(!m.gone(ms(1010)));
        assert!(m.gone(ms(2000)));
    }

    #[test]
    fn resting_on_clips_opens_its_flyout_and_a_press_opens_it_at_once() {
        let (mut m, tokens) = menu((2400, 1420), false);
        let clips = middle(m.placed().rows[CLIPS]);
        m.point(Some(clips), ms(500), &tokens);
        assert!(!m.flyout_open());
        let due = m.due().expect("the flyout waits for the hand to rest");
        assert_eq!(due, ms(500) + tokens.beats(tokens.tray.flyout_beats));
        // Moving within Clips keeps the wait as it was.
        m.point(Some((clips.0 + 2.0, clips.1)), ms(600), &tokens);
        assert_eq!(m.due(), Some(due));
        m.tick(due, &tokens);
        assert!(m.flyout_open(), "opened in silence");
        // The second of its entries: the folder.
        let folder = middle(m.placed().flyout_rows[1]);
        m.point(Some(folder), ms(1500), &tokens);
        assert_eq!(
            m.release(folder, ms(1500), &tokens),
            Some(Out::Chose(Choice::ClipsInExplorer))
        );

        let (mut m, tokens) = menu((2400, 1420), false);
        let clips = middle(m.placed().rows[CLIPS]);
        assert_eq!(m.release(clips, ms(400), &tokens), Some(Out::Opened));
        assert!(m.flyout_open());
        assert_eq!(
            m.release(middle(m.placed().flyout_rows[0]), ms(700), &tokens),
            Some(Out::Chose(Choice::ClipsInGlint))
        );
    }

    #[test]
    fn a_hand_crossing_another_entry_toward_the_flyout_never_shuts_it() {
        let (mut m, tokens) = menu((2400, 1420), false);
        let rows = m.placed().rows;
        m.release(middle(rows[CLIPS]), ms(400), &tokens);
        // Over Pause on its way, briefly, then into the flyout.
        m.point(Some(middle(rows[2])), ms(500), &tokens);
        assert!(m.flyout_open());
        m.point(Some(middle(m.placed().flyout_rows[1])), ms(550), &tokens);
        m.tick(ms(2000), &tokens);
        assert!(m.flyout_open(), "the wait was let go");
        // Resting on Pause closes it.
        m.point(Some(middle(rows[2])), ms(3000), &tokens);
        let due = m.due().expect("closing waits too");
        m.tick(due, &tokens);
        assert!(!m.flyout_open());
    }

    #[test]
    fn the_keys_walk_round_open_the_flyout_and_choose() {
        let (mut m, tokens) = menu((2400, 1420), true);
        m.key(Key::Down, ms(400), &tokens);
        m.key(Key::Down, ms(410), &tokens);
        assert_eq!(m.lit, Some(Spot(Panel::Menu, CLIPS)));
        assert_eq!(m.key(Key::Right, ms(420), &tokens), Some(Out::Opened));
        assert_eq!(m.lit, Some(Spot(Panel::Flyout, 0)));
        m.key(Key::Up, ms(430), &tokens);
        assert_eq!(
            m.lit,
            Some(Spot(Panel::Flyout, 1)),
            "round within the flyout"
        );
        m.key(Key::Escape, ms(440), &tokens);
        assert!(!m.flyout_open());
        assert_eq!(m.lit, Some(Spot(Panel::Menu, CLIPS)));
        m.key(Key::Down, ms(450), &tokens);
        assert_eq!(
            m.key(Key::Enter, ms(460), &tokens),
            Some(Out::Chose(Choice::Resume)),
            "paused, the menu offers Resume"
        );
        let (mut m, tokens) = menu((2400, 1420), false);
        m.key(Key::Escape, ms(400), &tokens);
        assert!(m.leaving());
    }

    #[test]
    fn a_press_off_the_menu_closes_it() {
        let (mut m, tokens) = menu((2400, 1420), false);
        assert_eq!(m.release((1.0, 1.0), ms(400), &tokens), None);
        assert!(m.leaving());
    }
}
