//! The window's chrome: the tabs, the window buttons and the buffer ring,
//! placed for the arrangement chosen, and the room they leave for a tab's content.
//! Laid out and drawn here, pure.
//!
//! Island: a glass capsule floats at the top
//! center of a strip that moves the window. Idle, it holds the glint, the place shown
//! and the buffer ring; open, the three places and the ring. Its size springs between
//! the two, the places sliding out from its middle as it widens. Its rim carries two
//! lights, warm and cool, turning on the ambient clock, and a comet runs once round
//! it on each navigation. A new place's name inks in from the left on the tab wipe's
//! timing. Rail: a glass rail down the left, the tabs at its head and the ring at its
//! foot. Docks: a glass bar across the top, the tabs at its left and the ring beside
//! the window buttons.
//!
//! A tab switch glides the selection from the old tab to the new one, on the content
//! wipe's timing; with reduced motion it fades across instead.

use glint_core::clock::Timestamp;
use glint_core::config::Arrangement;
use glint_core::tokens::Tokens;
use glint_ui::icons::Icon;
use glint_ui::scene::{Ink, Rect, Surface};
use glint_ui::strings;
use glint_ui::text::Weight;

use crate::app::{App, Tab};
use crate::view::{Painter, Target};

/// A side or a corner of the window, where it is sized from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Edge {
    /// The left side.
    Left,
    /// The right side.
    Right,
    /// The top.
    Top,
    /// The foot.
    Bottom,
    /// The top left corner.
    TopLeft,
    /// The top right corner.
    TopRight,
    /// The bottom left corner.
    BottomLeft,
    /// The bottom right corner.
    BottomRight,
}

/// The edge `(x, y)` is on, in a window `w` by `h` whose edges reach `grip` into it
/// (all in one unit). The window has no frame of its own, so its edges are its
/// own outermost pixels; a corner is where two edges meet.
pub fn edge(x: f64, y: f64, w: f64, h: f64, grip: f64) -> Option<Edge> {
    let (left, right) = (x < grip, x >= w - grip);
    let (top, bottom) = (y < grip, y >= h - grip);
    Some(match (left, right, top, bottom) {
        (true, _, true, _) => Edge::TopLeft,
        (_, true, true, _) => Edge::TopRight,
        (true, _, _, true) => Edge::BottomLeft,
        (_, true, _, true) => Edge::BottomRight,
        (true, ..) => Edge::Left,
        (_, true, ..) => Edge::Right,
        (_, _, true, _) => Edge::Top,
        (_, _, _, true) => Edge::Bottom,
        _ => return None,
    })
}

/// What a maximized window leaves of a side a hidden taskbar slides in from, px.
/// Windows takes a window that covers the whole display for a full screen one, and
/// the pointer at that side no longer brings the taskbar.
const LEFT_TO_A_TASKBAR: i32 = 2;

/// A maximized window's `[left, top, right, bottom]`, px, clear of the sides a
/// taskbar hides at (`hidden`, in the same order).
pub fn clear_of_taskbars(rect: [i32; 4], hidden: [bool; 4]) -> [i32; 4] {
    let give = |side: usize| i32::from(hidden[side]) * LEFT_TO_A_TASKBAR;
    let [left, top, right, bottom] = rect;
    [
        left + give(0),
        top + give(1),
        right - give(2),
        bottom - give(3),
    ]
}

/// Where the chrome puts everything, in logical px.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Chrome {
    /// The arrangement laid out.
    pub arrangement: Arrangement,
    /// The navigation's glass: the Island as it is (idle or open), the rail or the bar.
    pub nav: Rect,
    /// The Island open: the places show.
    pub opened: bool,
    /// The idle Island.
    pub idle: Rect,
    /// The open Island.
    pub open: Rect,
    /// The tabs, in [`Tab::ALL`] order (in the Island, where they are when it is open).
    pub tabs: [Rect; 3],
    /// The buffer ring: what the replay buffer holds; a click saves it.
    pub ring: Rect,
    /// Minimize.
    pub minimize: Rect,
    /// Maximize, or restore.
    pub maximize: Rect,
    /// Close.
    pub close: Rect,
    /// The strip along the top that moves the window where nothing else is.
    pub strip: Rect,
    /// What is left for a tab's content.
    pub content: Rect,
    /// Where the idle Island holds the place's name, or the library's kept query.
    pub place: Rect,
}

impl Chrome {
    /// The chrome of a window of `size` in `arrangement`, the Island `opened` or not.
    pub fn new(arrangement: Arrangement, opened: bool, size: (f64, f64), tokens: &Tokens) -> Self {
        let (w, h) = size;
        let t = &tokens.layout;
        let s = &tokens.space;
        let by = (t.tab_bar - t.row) / 2.0;
        // Flush in the top right and as tall as the bar, as Windows draws its own
        // in a tall title bar, so their glyphs sit on the bar's line.
        let bw = t.window_button;
        let bh = match arrangement {
            Arrangement::Island => tokens.island.strip(),
            Arrangement::Rail | Arrangement::Docks => t.tab_bar,
        };
        let close = Rect::new(w - bw, 0.0, bw, bh);
        let maximize = Rect::new(w - 2.0 * bw, 0.0, bw, bh);
        let minimize = Rect::new(w - 3.0 * bw, 0.0, bw, bh);
        let mut c = Chrome {
            arrangement,
            minimize,
            maximize,
            close,
            strip: Rect::new(0.0, 0.0, w, t.tab_bar),
            ..Chrome::default()
        };
        match arrangement {
            Arrangement::Island => {
                // Idle: the glint, the place, the ring. Open: the glint, the three
                // places, the ring. Centered in a strip as tall as it with its gaps.
                let k = &tokens.island;
                let inset = (k.height - t.row) / 2.0;
                let (idle_w, open_w) = tokens.island_widths();
                c.idle = Rect::new((w - idle_w) / 2.0, k.top, idle_w, k.height);
                c.open = Rect::new((w - open_w) / 2.0, k.top, open_w, k.height);
                c.opened = opened;
                c.nav = if opened { c.open } else { c.idle };
                for (i, r) in c.tabs.iter_mut().enumerate() {
                    let x = c.open.x + inset + t.row + i as f64 * (t.dock_tab + s.xs);
                    *r = Rect::new(x, c.open.y + inset, t.dock_tab, t.row);
                }
                c.ring = Rect::new(
                    c.nav.x + c.nav.w - inset - t.row,
                    c.nav.y + inset,
                    t.row,
                    t.row,
                );
                c.place = Rect::new(
                    c.idle.x + inset + t.row,
                    c.idle.y + inset,
                    t.dock_tab,
                    t.row,
                );
                c.strip = Rect::new(0.0, 0.0, w, k.strip());
                c.content = Rect::new(0.0, k.strip(), w, (h - k.strip()).max(0.0));
            }
            Arrangement::Rail => {
                c.nav = Rect::new(0.0, 0.0, t.rail, h);
                let cell = t.row * 1.5;
                for (i, r) in c.tabs.iter_mut().enumerate() {
                    let y = s.md + i as f64 * (cell + s.xs);
                    *r = Rect::new(s.sm, y, t.rail - 2.0 * s.sm, cell);
                }
                c.ring = Rect::new((t.rail - t.row) / 2.0, h - s.lg - t.row, t.row, t.row);
                c.content = Rect::new(
                    t.rail,
                    t.tab_bar,
                    (w - t.rail).max(0.0),
                    (h - t.tab_bar).max(0.0),
                );
            }
            Arrangement::Docks => {
                c.nav = Rect::new(0.0, 0.0, w, t.tab_bar);
                for (i, r) in c.tabs.iter_mut().enumerate() {
                    let x = s.md + i as f64 * (t.dock_tab + s.xs);
                    *r = Rect::new(x, by, t.dock_tab, t.row);
                }
                c.ring = Rect::new(minimize.x - s.lg - t.row, by, t.row, t.row);
                c.content = Rect::new(0.0, t.tab_bar, w, (h - t.tab_bar).max(0.0));
            }
        }
        c
    }

    /// How near the point is to the Island, 0 at `reach` px or farther to 1 on it,
    /// eased so the light rises smoothly; 0 in the other arrangements.
    pub fn nearness(&self, x: f64, y: f64, reach: f64) -> f64 {
        if self.arrangement != Arrangement::Island {
            return 0.0;
        }
        let r = self.idle;
        let dx = (r.x - x).max(x - (r.x + r.w)).max(0.0);
        let dy = (r.y - y).max(y - (r.y + r.h)).max(0.0);
        let t = (dx.hypot(dy) / reach.max(1e-6)).clamp(0.0, 1.0);
        let s = t * t * (3.0 - 2.0 * t);
        1.0 - s
    }

    /// Whether the point is over the Island (false in the other arrangements).
    pub fn over(&self, x: f64, y: f64) -> bool {
        let r = self.nav;
        self.arrangement == Arrangement::Island
            && x >= r.x
            && x < r.x + r.w
            && y >= r.y
            && y < r.y + r.h
    }

    /// The controls that take the pointer, without the strip (it goes under the
    /// content); the tabs only once first run is over, and in the Island only while
    /// it is open.
    pub fn regions(&self, app: &App) -> Vec<(Rect, Target)> {
        let mut out = Vec::new();
        if app.first_run.is_none() {
            let island = self.arrangement == Arrangement::Island;
            if island {
                out.push((self.nav, Target::Island));
                // The library's kept query, where the place's name was: back into
                // its search.
                if !self.opened && app.query_kept() {
                    out.push((self.place, Target::Search));
                }
            }
            if !island || self.opened {
                for (r, tab) in self.tabs.iter().zip(Tab::ALL) {
                    out.push((*r, Target::Tab(tab)));
                }
            }
            out.push((self.ring, Target::Ring));
        }
        out.push((self.minimize, Target::Minimize));
        out.push((self.maximize, Target::Maximize));
        out.push((self.close, Target::Close));
        out
    }
}

/// The selection's rectangle at `p` along the tabs: a tab's own at a whole index,
/// between two in between.
fn along(c: &Chrome, p: f64) -> Rect {
    let p = p.clamp(0.0, (c.tabs.len() - 1) as f64);
    let i = p.floor() as usize;
    let j = (i + 1).min(c.tabs.len() - 1);
    let (a, b, f) = (c.tabs[i], c.tabs[j], p - i as f64);
    let lerp = |x: f64, y: f64| x + (y - x) * f;
    Rect::new(
        lerp(a.x, b.x),
        lerp(a.y, b.y),
        lerp(a.w, b.w),
        lerp(a.h, b.h),
    )
}

/// Draws the chrome over the content.
pub(crate) fn draw(p: &mut Painter<'_>, app: &App, c: &Chrome, now: Timestamp) {
    let tokens = p.tokens;
    let rest = tokens.look.disabled;
    let dim = rest + (1.0 - rest) * app.content_shown(tokens, now);
    if c.arrangement == Arrangement::Island {
        // It becomes the search, or the library's: it gives
        // way as the search grows from it.
        let whole = p.alpha;
        let grown = app.palette.openness(now).max(app.seek_openness(now));
        p.alpha = whole * (1.0 - grown).clamp(0.0, 1.0);
        island(p, app, c, now, dim);
        p.alpha = whole;
    } else {
        p.glass_item("nav", c.nav, 0.0, Surface::Chrome);
        let on = selection(p, app, c, now, tokens.shape.radius_sm, dim);
        tabs(p, app, c, on, tokens.shape.radius_sm, dim);
        ring(p, app, c.ring, dim);
    }
    window_buttons(p, app, c);
}

/// The window's own buttons. Square, as Windows draws its own; close turns its red under
/// the pointer.
pub(crate) fn window_buttons(p: &mut Painter<'_>, app: &App, c: &Chrome) {
    let maximize = if app.maximized {
        Icon::Restore
    } else {
        Icon::Maximize
    };
    for (r, icon, target) in [
        (c.minimize, Icon::Minimize, Target::Minimize),
        (c.maximize, maximize, Target::Maximize),
        (c.close, Icon::Close, Target::Close),
    ] {
        let ink = match (app.hover == target, target == Target::Close) {
            (true, true) => {
                p.fill("window close hover", r, 0.0, Ink::Close, 1.0);
                Ink::OnClose
            }
            (true, false) => {
                p.fill("window button hover", r, 0.0, Ink::Fill, 1.0);
                Ink::Primary
            }
            (false, _) => Ink::Secondary,
        };
        p.icon("window button", icon, r.center(), ink, 1.0);
    }
}

/// The selection over the tabs: gliding, or with reduced motion fading across. Which
/// tabs it lights.
fn selection(
    p: &mut Painter<'_>,
    app: &App,
    c: &Chrome,
    now: Timestamp,
    radius: f64,
    dim: f64,
) -> [bool; 3] {
    let tokens = p.tokens;
    let (start, to, k) = app.tab_glide(tokens, now);
    if app.reduced {
        let (a, b) = (along(c, start), along(c, to));
        p.chosen("tab selected", a, radius, (1.0 - k) * dim);
        p.chosen("tab selected", b, radius, k * dim);
        let at = if k < 0.5 { a } else { b };
        std::array::from_fn(|i| c.tabs[i] == at)
    } else {
        // A drop: its front leads and lights the tab it goes to.
        let (back, front) = app.tab_span(tokens, now);
        let lead = along(c, front);
        let r = glint_ui::pill::stretch(lead, along(c, back), tokens.motion.liquid.squash);
        p.chosen("tab selected", r, radius, dim);
        let (cx, cy) = lead.center();
        std::array::from_fn(|i| {
            let t = c.tabs[i];
            (cx - t.center().0).abs() < t.w / 2.0 && (cy - t.center().1).abs() < t.h / 2.0
        })
    }
}

/// Each tab's face, with a fill under the pointer where it is not lit.
fn tabs(p: &mut Painter<'_>, app: &App, c: &Chrome, on: [bool; 3], radius: f64, dim: f64) {
    for (i, tab) in Tab::ALL.iter().enumerate() {
        let r = c.tabs[i];
        if !on[i] && app.hover == Target::Tab(*tab) {
            p.fill("tab hover", r, radius, Ink::Fill, dim);
        }
        tab_face(p, app, c, *tab, r, on[i], dim);
    }
}

/// The Island at `now`: its glass sized between idle and open, its rim, the glint at
/// its left and the ring at its right; idle, the place shown, inking in after a
/// navigation; open, the places, sliding out from its middle as it widens.
fn island(p: &mut Painter<'_>, app: &App, c: &Chrome, now: Timestamp, dim: f64) {
    let tokens = p.tokens;
    let (t, k) = (&tokens.layout, &tokens.island);
    let o = app.island.openness(now);
    let width = (c.idle.w + (c.open.w - c.idle.w) * o).max(c.idle.h);
    let (cx, _) = c.idle.center();
    let r = Rect::new(cx - width / 2.0, c.idle.y, width, c.idle.h);
    let radius = r.h / 2.0;
    p.glass_item("island", r, radius, Surface::Chrome);
    let turn_s = tokens.beats(k.turn_beats).as_secs_f64().max(1e-6);
    let turn = (app.sky / turn_s).rem_euclid(1.0);
    let comet = app.island.comet.sample(tokens, now);
    let (head, light, swell) = comet.map_or((0.0, 0.0, 0.0), |c| (c.head, c.intensity, c.swell));
    let whole = p.alpha;
    p.alpha = whole * dim;
    // Its lights rise as the pointer comes near, and are whole while it is open;
    // a comet runs round whatever they are.
    let near = app.island.glow(now).max(o.clamp(0.0, 1.0));
    p.rim(
        "island rim",
        r,
        radius,
        turn,
        k.strength * near * (1.0 + swell),
        head,
        light,
    );
    p.alpha = whole;

    let inset = (k.height - t.row) / 2.0;
    let mark = Rect::new(r.x + inset, r.y + inset, t.row, t.row);
    p.glint_mark("island glint", mark.center(), t.icon, Ink::Accent, dim);
    // A newer Glint is out: idle, the dot rides on the glint; open, on
    // System's place.
    if app.system.release.is_some() && o < 0.5 {
        update_dot(p, mark.center(), dim * (1.0 - 2.0 * o));
    }
    let ring_at = Rect::new(r.x + r.w - inset - t.row, r.y + inset, t.row, t.row);
    ring(p, app, ring_at, dim);

    // Idle: the place shown. It inks in from the left after a navigation, and as
    // the Island closes; it goes the other way as it opens.
    let idle = (1.0 - 2.0 * o).clamp(0.0, 1.0);
    if idle > 0.0 {
        let place = Rect::new(mark.x + mark.w, mark.y, t.dock_tab, t.row);
        let (_, _, wipe) = app.tab_glide(tokens, now);
        let query = &app.clips.query.text;
        if !app.seeking() || query.is_empty() {
            inked_place(p, app.tab, place, wipe.min(idle), app.reduced, dim);
        } else if app.seek_openness(now) <= 0.0 {
            // The library's query in the place's stead; while the
            // search is grown from it, the search carries it.
            kept(p, query, place, idle * dim);
        }
    }
    // Open: the places, coming as it opens, from its middle out.
    let open = (2.0 * o - 1.0).clamp(0.0, 1.0);
    if open > 0.0 {
        let spread = width / c.open.w.max(1.0);
        let mut moved = *c;
        for (i, tab) in moved.tabs.iter_mut().enumerate() {
            let (tx, _) = c.tabs[i].center();
            tab.x = cx + (tx - cx) * spread - tab.w / 2.0;
        }
        p.alpha = whole * open;
        let on = std::array::from_fn(|i| Tab::ALL[i] == app.tab);
        for (i, lit) in on.iter().enumerate() {
            if *lit {
                p.chosen("tab selected", moved.tabs[i], t.row / 2.0, dim);
            }
        }
        tabs(p, app, &moved, on, t.row / 2.0, dim);
        p.alpha = whole;
    }
}

/// The place's glyph and name in `r`, inked in from the left: `ink` 0 shows nothing,
/// 1 all of it. Each letter comes in as the front passes it, over a glyph's width;
/// with reduced motion the whole fades in instead.
fn inked_place(p: &mut Painter<'_>, tab: Tab, r: Rect, ink: f64, reduced: bool, dim: f64) {
    let tokens = p.tokens;
    let (t, s) = (&tokens.layout, &tokens.space);
    let (icon, word) = face(tab);
    let size = tokens.type_.body;
    let width = p.text_width(word, size, Weight::Regular);
    let x0 = r.x + ((r.w - t.icon - s.sm - width) / 2.0).max(0.0);
    let cy = r.y + r.h / 2.0;
    let total = t.icon + s.sm + width;
    let front = ink * (total + t.icon);
    let shown = |x: f64| {
        if reduced {
            ink.clamp(0.0, 1.0)
        } else {
            ((front - x) / t.icon).clamp(0.0, 1.0)
        }
    };
    p.icon(
        "island place icon",
        icon,
        (x0 + t.icon / 2.0, cy),
        Ink::Accent,
        dim * shown(0.0),
    );
    if ink >= 1.0 {
        p.text(
            "island place",
            word,
            size,
            Weight::Regular,
            x0 + t.icon + s.sm,
            cy,
            Ink::Primary,
            dim,
        );
        return;
    }
    for (i, ch) in word.char_indices() {
        let x = p.text_width(&word[..i], size, Weight::Regular);
        let at = t.icon + s.sm + x;
        let letter = &word[i..i + ch.len_utf8()];
        p.text(
            "island place",
            letter,
            size,
            Weight::Regular,
            x0 + at,
            cy,
            Ink::Primary,
            dim * shown(at),
        );
    }
}

/// Where a kept query sits in the Island's place `r`: its glyph's middle, its
/// words' start and their room, centered as the place's name is.
pub(crate) fn kept_at(p: &mut Painter<'_>, query: &str, r: Rect) -> (f64, f64, f64) {
    let tokens = p.tokens;
    let (t, s) = (&tokens.layout, &tokens.space);
    let room = (r.w - t.icon - s.sm).max(0.0);
    let width = p
        .text_width(query, tokens.type_.body, Weight::Regular)
        .min(room);
    let x0 = r.x + ((room - width) / 2.0).max(0.0);
    (x0 + t.icon / 2.0, x0 + t.icon + s.sm, room)
}

/// The library's kept query in the Island's place `r`: the search's glyph and
/// the words, cut to the place.
fn kept(p: &mut Painter<'_>, query: &str, r: Rect, alpha: f64) {
    let (glyph, x, room) = kept_at(p, query, r);
    let whole = p.alpha;
    p.alpha = whole * alpha;
    crate::palette_view::line(p, (glyph, x, r.y + r.h / 2.0), room, query, None);
    p.alpha = whole;
}

/// A tab's glyph and one word.
pub(crate) fn face(tab: Tab) -> (Icon, &'static str) {
    match tab {
        Tab::Studio => (Icon::Studio, strings::STUDIO),
        Tab::Clips => (Icon::Clips, strings::CLIPS),
        Tab::System => (Icon::System, strings::SYSTEM),
    }
}

/// A tab's icon and its one-word name: side by side in the dock and the bar, the
/// name under the icon in the rail.
fn tab_face(p: &mut Painter<'_>, app: &App, c: &Chrome, tab: Tab, r: Rect, on: bool, dim: f64) {
    let tokens = p.tokens;
    let (t, s) = (&tokens.layout, &tokens.space);
    let (icon, word) = face(tab);
    let ink = if on { Ink::Accent } else { Ink::Secondary };
    let icon_at = if c.arrangement == Arrangement::Rail {
        let size = tokens.type_.label;
        let line = size * tokens.type_.line;
        let top = r.y + (r.h - t.icon - s.xs - line) / 2.0;
        let width = p.text_width(word, size, Weight::Regular);
        let (cx, _) = r.center();
        p.text(
            "tab name",
            word,
            size,
            Weight::Regular,
            cx - width / 2.0,
            top + t.icon + s.xs + line / 2.0,
            ink,
            dim,
        );
        (cx, top + t.icon / 2.0)
    } else {
        let size = tokens.type_.body;
        let width = p.text_width(word, size, Weight::Regular);
        let x0 = r.x + ((r.w - t.icon - s.sm - width) / 2.0).max(0.0);
        let cy = r.y + r.h / 2.0;
        p.text(
            "tab name",
            word,
            size,
            Weight::Regular,
            x0 + t.icon + s.sm,
            cy,
            ink,
            dim,
        );
        (x0 + t.icon / 2.0, cy)
    };
    p.icon("tab icon", icon, icon_at, ink, dim);
    // A newer Glint is out: a dot on System's icon, wherever the window is.
    if tab == Tab::System && app.system.release.is_some() {
        update_dot(p, icon_at, dim);
    }
}

/// The dot that says a newer Glint is out, at the top right of the glyph centered at
/// `icon_at`.
fn update_dot(p: &mut Painter<'_>, icon_at: (f64, f64), opacity: f64) {
    let tokens = p.tokens;
    let (t, s) = (&tokens.layout, &tokens.space);
    p.fill(
        "update dot",
        Rect::centered(
            icon_at.0 + t.icon / 2.0,
            icon_at.1 - t.icon / 2.0,
            s.sm,
            s.sm,
        ),
        s.sm / 2.0,
        Ink::Accent,
        opacity,
    );
}

/// What the replay buffer holds now, as a ring with its seconds inside. A cold
/// change empties it, visibly, and it refills; a click saves it (as the hotkey).
/// With the service gone it holds nothing: the last status is not a promise.
fn ring(p: &mut Painter<'_>, app: &App, r: Rect, dim: f64) {
    let tokens = p.tokens;
    let (t, s) = (&tokens.layout, &tokens.space);
    if app.hover == Target::Ring {
        p.fill("ring hover", r, r.w / 2.0, Ink::Fill, 1.0);
    }
    let center = r.center();
    // As large as its cell allows, with a little of the hover wash round it.
    let radius = r.w / 2.0 - s.xs / 2.0 - t.nav_ring / 2.0;
    p.arc(
        "buffer ring",
        center,
        radius,
        t.nav_ring,
        1.0,
        tokens.look.ring_rest * dim,
    );
    let Some(status) = app.status.as_ref().filter(|_| app.connected) else {
        return;
    };
    let max = f64::from(status.buffer.max_seconds.max(1)) * 1000.0;
    let held = (status.buffer.span_ms as f64 / max).clamp(0.0, 1.0);
    if held > 0.0 {
        p.arc("buffer held", center, radius, t.nav_ring, held, dim);
    }
    let secs = format!("{}", status.buffer.span_ms / 1000);
    let size = seconds_size(p, &secs, status.buffer.max_seconds, radius);
    let width = p.text_width(&secs, size, Weight::Regular);
    p.text(
        "buffer seconds",
        &secs,
        size,
        Weight::Regular,
        center.0 - width / 2.0,
        center.1,
        Ink::Primary,
        dim,
    );
}

/// The size the ring's seconds are drawn at: never more than a label, and never
/// crowding the stroke. Two digits sit a grid step (`space.xs`) inside the ring's
/// inner edge, corners included. Three, which are wider, are drawn no larger than
/// two, with their corners at least half a step inside. Sized for the widest number
/// the buffer can show, so the seconds keep their size as it fills.
fn seconds_size(p: &mut Painter<'_>, secs: &str, max_seconds: u32, radius: f64) -> f64 {
    let tokens = p.tokens;
    let (label, step) = (tokens.type_.label, tokens.space.xs);
    let inner = radius - tokens.layout.nav_ring / 2.0;
    // The size at which the widest of `texts` keeps its ink's corners `gap` inside.
    let mut fit = |texts: &[String], gap: f64| {
        let (w, h) = texts
            .iter()
            .map(|t| p.ink_size(t, label, Weight::Regular))
            .fold((0.0f64, 0.0f64), |a, b| (a.0.max(b.0), a.1.max(b.1)));
        let reach = (w / 2.0).hypot(h / 2.0);
        if reach > 0.0 {
            label.min(label * (inner - gap) / reach)
        } else {
            label
        }
    };
    let two = fit(&["00".to_owned(), "88".to_owned()], step);
    let digits = max_seconds.max(1).to_string();
    let widest = [
        secs.to_owned(),
        "0".repeat(digits.len()),
        "8".repeat(digits.len()),
        digits,
    ];
    two.min(fit(&widest, step / 2.0))
}

#[cfg(test)]
mod tests {
    use super::{Edge, clear_of_taskbars, edge};

    /// A display with a taskbar hidden at its bottom, and one with one on its left.
    #[test]
    fn a_maximized_window_leaves_a_hidden_taskbar_its_side() {
        let first = [0, 0, 1920, 1080];
        let second = [-2560, 0, 0, 1440];
        let none = [false; 4];
        assert_eq!(clear_of_taskbars(first, none), first);
        let bottom = [false, false, false, true];
        assert_eq!(clear_of_taskbars(first, bottom), [0, 0, 1920, 1078]);
        let left = [true, false, false, false];
        assert_eq!(clear_of_taskbars(second, left), [-2558, 0, 0, 1440]);
    }

    #[test]
    fn the_window_is_sized_from_its_outermost_pixels() {
        let at = |x, y| edge(x, y, 800.0, 600.0, 8.0);
        assert_eq!(at(400.0, 300.0), None, "the middle is the window's own");
        assert_eq!(at(0.0, 300.0), Some(Edge::Left));
        assert_eq!(at(7.9, 300.0), Some(Edge::Left));
        assert_eq!(at(8.0, 300.0), None);
        assert_eq!(at(799.0, 300.0), Some(Edge::Right));
        assert_eq!(at(792.0, 300.0), Some(Edge::Right));
        assert_eq!(at(791.9, 300.0), None);
        assert_eq!(at(400.0, 0.0), Some(Edge::Top));
        assert_eq!(at(400.0, 599.0), Some(Edge::Bottom));
        assert_eq!(at(2.0, 3.0), Some(Edge::TopLeft));
        assert_eq!(at(798.0, 1.0), Some(Edge::TopRight));
        assert_eq!(at(1.0, 598.0), Some(Edge::BottomLeft));
        assert_eq!(at(799.0, 599.0), Some(Edge::BottomRight));
    }
}
