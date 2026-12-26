//! The Island as a search, laid out and drawn. It grows from the Island
//! into a wide capsule at the window's top holding what is typed, after a glyph
//! that says it is a search; what it finds comes under it on glass, each by its
//! glyph and name (a setting with its page's glyph at the right), the chosen one a
//! drop of glass. Closing, it goes back into the Island.
//!
//! Over the library it is the library's search instead: the same
//! capsule holding what is typed, the library under it finding as it is typed, and
//! a clear at its right while there is a query. A kept query glides out of the
//! Island's place into the capsule as it grows, and back.

use glint_core::clock::Timestamp;
use glint_core::tokens::Tokens;
use glint_ui::icons::Icon;
use glint_ui::pill::{along, liquid};
use glint_ui::scene::{Ink, Rect, Surface};
use glint_ui::text::Weight;

use crate::app::App;
use crate::chrome::Chrome;
use crate::clips::Field;
use crate::view::{Painter, Target};

/// Where the search's parts are while it is open.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct PaletteLayout {
    /// The capsule, where the Island is.
    pub capsule: Rect,
    /// The glass under it holding what it finds (no height: nothing found).
    pub list: Rect,
    /// Each find's row, best first.
    pub rows: Vec<Rect>,
}

impl PaletteLayout {
    /// What takes the pointer: its glass, and each find.
    pub fn regions(&self) -> Vec<(Rect, Target)> {
        let mut out = vec![(self.capsule, Target::None), (self.list, Target::None)];
        out.extend(
            self.rows
                .iter()
                .enumerate()
                .map(|(i, r)| (*r, Target::Hit(i))),
        );
        out
    }
}

/// The capsule the Island grows into as a search, in a window `size` big.
fn capsule(size: (f64, f64), tokens: &Tokens) -> Rect {
    let (s, k) = (&tokens.space, &tokens.island);
    let w = k.search.width.min(size.0 - 2.0 * s.xl).max(k.height);
    Rect::new((size.0 - w) / 2.0, k.top, w, k.height)
}

/// Where the library's search is while it shows.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct SeekLayout {
    /// The capsule, where the Island is.
    pub capsule: Rect,
    /// The clear, at its right.
    pub clear: Rect,
}

impl SeekLayout {
    /// What takes the pointer: the capsule, which keeps the typing, and the clear
    /// while there is something to clear.
    pub fn regions(&self, app: &App) -> Vec<(Rect, Target)> {
        let mut out = vec![(self.capsule, Target::Search)];
        if !app.clips.query.text.is_empty() {
            out.push((self.clear, Target::SearchClear));
        }
        out
    }
}

/// The library's search in a window `size` big.
pub fn seek_layout(size: (f64, f64), tokens: &Tokens) -> SeekLayout {
    let (t, k) = (&tokens.layout, &tokens.island);
    let capsule = capsule(size, tokens);
    let inset = (k.height - t.row) / 2.0;
    let clear = Rect::new(
        capsule.x + capsule.w - inset - t.row,
        capsule.y + inset,
        t.row,
        t.row,
    );
    SeekLayout { capsule, clear }
}

/// The search of `app` in a window `size` big.
pub fn layout(app: &App, size: (f64, f64), tokens: &Tokens) -> PaletteLayout {
    let (t, s) = (&tokens.layout, &tokens.space);
    let capsule = capsule(size, tokens);
    let w = capsule.w;
    let n = app.palette.hits.len();
    let pad = s.xs;
    let h = if n == 0 {
        0.0
    } else {
        n as f64 * t.row + 2.0 * pad
    };
    let list = Rect::new(capsule.x, capsule.y + capsule.h + s.sm, w, h);
    let rows = (0..n)
        .map(|i| {
            Rect::new(
                list.x + pad,
                list.y + pad + i as f64 * t.row,
                list.w - 2.0 * pad,
                t.row,
            )
        })
        .collect();
    PaletteLayout {
        capsule,
        list,
        rows,
    }
}

fn lerp(a: Rect, b: Rect, k: f64) -> Rect {
    Rect::new(
        a.x + (b.x - a.x) * k,
        a.y + (b.y - a.y) * k,
        a.w + (b.w - a.w) * k,
        a.h + (b.h - a.h) * k,
    )
}

/// Draws the search while any of it shows: growing from the Island (`chrome.idle`
/// in the Island's arrangement, else a point at the capsule's middle), its words
/// and finds coming in over the second half of its growth. With reduced motion it
/// does not grow: it fades in place on the same timing.
pub(crate) fn draw(
    p: &mut Painter<'_>,
    app: &App,
    chrome: &Chrome,
    l: &PaletteLayout,
    now: Timestamp,
) {
    let o = app.palette.openness(now);
    let whole = p.alpha;
    let Some(r) = grown(p, app, chrome, l.capsule, o) else {
        return;
    };
    let (t, k) = (&p.tokens.layout, &p.tokens.island);
    // Its words and finds come in over the second half of its growth.
    let inner = late(app, o);
    p.alpha = whole * inner;
    let inset = (k.height - t.row) / 2.0;
    let cy = r.y + r.h / 2.0;
    let x = r.x + inset + t.row;
    let room = (r.x + r.w - inset - x).max(0.0);
    let glyph = r.x + inset + t.row / 2.0;
    line(
        p,
        (glyph, x, cy),
        room,
        &app.palette.query,
        app.palette.open.then_some(app.palette.fresh),
    );
    finds(p, app, l, inner, now);
    p.alpha = whole;
}

/// The capsule's glass and rim at openness `o`, grown from the Island (or a point
/// at its middle in the other arrangements; in place with reduced motion), and
/// faded by `o`; the painter's fade is left at that for what goes in it. `None`
/// while none of it shows.
fn grown(p: &mut Painter<'_>, app: &App, chrome: &Chrome, capsule: Rect, o: f64) -> Option<Rect> {
    if o <= 0.0 {
        return None;
    }
    let tokens = p.tokens;
    let k = &tokens.island;
    let from = if chrome.arrangement == glint_core::config::Arrangement::Island {
        chrome.idle
    } else {
        let (cx, cy) = capsule.center();
        Rect::new(cx, cy, 0.0, 0.0)
    };
    let r = if app.reduced {
        capsule
    } else {
        lerp(from, capsule, o)
    };
    let radius = r.h / 2.0;
    p.alpha *= o.clamp(0.0, 1.0);
    p.glass_item("search", r, radius, Surface::Chrome);
    let turn_s = tokens.beats(k.turn_beats).as_secs_f64().max(1e-6);
    p.rim(
        "search rim",
        r,
        radius,
        (app.sky / turn_s).rem_euclid(1.0),
        k.strength,
        0.0,
        0.0,
    );
    Some(r)
}

/// Draws the library's search while any of it shows: the capsule
/// grown from the Island, the search's glyph and what is typed, the caret while it
/// is typed in, and the clear while there is a query. A query the Island held
/// glides from its place there to the capsule's start as it grows, whole all the
/// way; otherwise the glyph and words come in over the second half of the growth,
/// as the search's do. With reduced motion it fades in place.
pub(crate) fn seek(
    p: &mut Painter<'_>,
    app: &App,
    chrome: &Chrome,
    l: &SeekLayout,
    now: Timestamp,
) {
    let o = app.seek_openness(now);
    let whole = p.alpha;
    let Some(r) = grown(p, app, chrome, l.capsule, o) else {
        return;
    };
    let query = &app.clips.query.text;
    let (t, k) = (&p.tokens.layout, &p.tokens.island);
    let island = chrome.arrangement == glint_core::config::Arrangement::Island;
    let carried = island && !query.is_empty() && !app.reduced;
    let late = late(app, o);
    let inset = (k.height - t.row) / 2.0;
    let cy = r.y + r.h / 2.0;
    let (mut glyph, mut x) = (r.x + inset + t.row / 2.0, r.x + inset + t.row);
    if carried {
        let (g0, x0, _) = crate::chrome::kept_at(p, query, chrome.place);
        glyph = g0 + (glyph - g0) * o;
        x = x0 + (x - x0) * o;
    }
    p.alpha = whole * if carried { 1.0 } else { late };
    let clear = if query.is_empty() { 0.0 } else { t.row };
    let room = (r.x + r.w - inset - clear - x).max(0.0);
    let typing = (app.clips.field == Some(Field::Search)).then_some(app.clips.draft_fresh);
    line(p, (glyph, x, cy), room, query, typing);
    if !query.is_empty() {
        p.alpha = whole * late;
        let at = (r.x + r.w - inset - t.row / 2.0, cy);
        p.icon("seek clear", Icon::Close, at, Ink::Secondary, 1.0);
    }
    p.alpha = whole;
}

/// How far a search's words have come in at openness `o`: over the second half
/// of its growth; with reduced motion, with it.
fn late(app: &App, o: f64) -> f64 {
    if app.reduced {
        o.clamp(0.0, 1.0)
    } else {
        (2.0 * o - 1.0).clamp(0.0, 1.0)
    }
}

/// A search's line: its glyph's middle, its words' start and the line's middle
/// at `at`, the words `text` cut to `room`, and the caret after them while it is
/// typed in (`typing`: whether they show chosen, then).
pub(crate) fn line(
    p: &mut Painter<'_>,
    at: (f64, f64, f64),
    room: f64,
    text: &str,
    typing: Option<bool>,
) {
    let tokens = p.tokens;
    let t = &tokens.layout;
    let (glyph, left, cy) = at;
    let size = tokens.type_.body;
    p.icon("search glyph", Icon::Search, (glyph, cy), Ink::Accent, 1.0);
    if typing == Some(false) {
        let room = room - 2.0 * t.hairline;
        let width = p.text_tail(
            "search text",
            text,
            size,
            Weight::Regular,
            left,
            cy,
            room,
            Ink::Primary,
        );
        let height = size * tokens.type_.line;
        p.fill(
            "search caret",
            Rect::new(
                left + width + t.hairline,
                cy - height / 2.0,
                t.hairline,
                height,
            ),
            0.0,
            Ink::Accent,
            1.0,
        );
    } else {
        let width = p.text_width(text, size, Weight::Regular).min(room);
        if typing.is_some() {
            p.chosen_text("search chosen", left, cy, width, size);
        }
        p.text_within(
            "search text",
            text,
            size,
            Weight::Regular,
            left,
            cy,
            room,
            Ink::Primary,
            1.0,
        );
    }
}

/// What it finds, on glass under the capsule, coming down from it as it opens.
fn finds(p: &mut Painter<'_>, app: &App, l: &PaletteLayout, k: f64, now: Timestamp) {
    if l.rows.is_empty() || k <= 0.0 {
        return;
    }
    let tokens = p.tokens;
    let (t, s) = (&tokens.layout, &tokens.space);
    let dy = if app.reduced { 0.0 } else { -(1.0 - k) * s.sm };
    let shift = |r: Rect| Rect::new(r.x, r.y + dy, r.w, r.h);
    p.glass_item(
        "search finds",
        shift(l.list),
        tokens.shape.radius_lg,
        Surface::Menu,
    );
    let rows: Vec<Rect> = l.rows.iter().map(|r| shift(*r)).collect();
    let palette = &app.palette;
    let radius = tokens.shape.radius_sm;
    // With reduced motion the chosen find fades across, from where it was;
    // else it is a drop.
    if let Some((from, k)) = palette.pill.fading(tokens, now) {
        for (place, strength) in [(from, 1.0 - k), (palette.at as f64, k)] {
            if let Some(r) = along(&rows, place) {
                p.chosen("search chosen", r, radius, strength);
            }
        }
    } else if let Some(r) = liquid(
        &rows,
        palette.pill.span(palette.at as f64, now, tokens),
        tokens,
    ) {
        p.chosen("search chosen", r, radius, 1.0);
    }
    for (r, &i) in rows.iter().zip(&palette.hits) {
        let Some(entry) = palette.entries.get(i) else {
            continue;
        };
        let cy = r.y + r.h / 2.0;
        // A clip shows its picture once read, else its glyph.
        let picture = entry
            .thumb
            .as_ref()
            .and_then(|path| app.clips.thumbs.get(path))
            .and_then(|p| p.clone());
        match picture {
            Some(picture) => {
                // In the glyph's place with a glyph's room around it, the
                // picture's own shape.
                let w = t.row - s.md;
                let h = w * 9.0 / 16.0;
                let at = Rect::new(r.x + (t.row - w) / 2.0, cy - h / 2.0, w, h);
                p.picture(
                    false,
                    "find picture",
                    at,
                    0.0,
                    tokens.shape.radius_xs,
                    &picture,
                    1.0,
                );
            }
            None => p.icon(
                "find glyph",
                entry.icon,
                (r.x + t.row / 2.0, cy),
                Ink::Secondary,
                1.0,
            ),
        }
        let x = r.x + t.row;
        let right = if entry.place.is_some() { t.row } else { s.sm };
        p.text_within(
            "find",
            &entry.name,
            tokens.type_.body,
            Weight::Regular,
            x,
            cy,
            (r.x + r.w - right - x).max(0.0),
            Ink::Primary,
            1.0,
        );
        if let Some(place) = entry.place {
            p.icon(
                "find place",
                place,
                (r.x + r.w - t.row / 2.0, cy),
                Ink::Secondary,
                1.0,
            );
        }
    }
}
