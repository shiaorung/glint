//! Settings controls: a switch, a segmented control, a field (picked
//! or typed) and a field's menu. Each tab lays its controls out; the menu is
//! placed here, over everything, and so is a popover. Drawn from tokens, pure.
//!
//! A switch that is on and a segment that is chosen are
//! the accent itself, with what sits on them in the ink made for it; a field
//! being typed in, or with its menu open, takes the accent edge; menus are glass
//! over everything. State changes are immediate (constant tier).

use glint_core::clock::Timestamp;
use glint_core::tokens::Tokens;
use glint_ui::icons::Icon;
use glint_ui::scene::{Ink, Rect, Surface};
use glint_ui::text::Weight;

use crate::app::App;
use crate::field::{Field, Menu};
use crate::view::{Painter, Target};

/// A field's menu, placed.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct MenuLayout {
    /// Whose menu (`None` before one is placed).
    pub field: Option<Field>,
    /// Its glass.
    pub rect: Rect,
    /// Each entry, in [`Field::presets`] order.
    pub items: Vec<Rect>,
}

/// `menu`'s place: under its field `under` where it fits in a window of `size`,
/// over it where it does not, else as low as it fits; over it first where it
/// `rise`s, as from a popover that opened upward, away from what it is for.
/// As wide as the field.
pub fn menu_layout(
    menu: Menu,
    under: Rect,
    (size, rise): ((f64, f64), bool),
    tokens: &Tokens,
) -> MenuLayout {
    let (t, s) = (&tokens.layout, &tokens.space);
    let n = menu.entries().len() as f64;
    let h = n * t.row + 2.0 * s.xs;
    let below = under.y + under.h + s.xs;
    let above = under.y - s.xs - h;
    let (fits_below, fits_above) = (below + h <= size.1 - s.sm, above >= s.sm);
    let y = if fits_above && (rise || !fits_below) {
        above
    } else if fits_below {
        below
    } else {
        (size.1 - s.sm - h).max(s.sm)
    };
    let w = under.w.max(t.row * 3.0);
    let x = if under.x + w > size.0 - s.sm {
        (under.x + under.w - w).max(s.sm)
    } else {
        under.x
    };
    let rect = Rect::new(x, y, w, h);
    let items = (0..menu.entries().len())
        .map(|i| {
            Rect::new(
                rect.x + s.xs,
                rect.y + s.xs + i as f64 * t.row,
                (w - 2.0 * s.xs).max(0.0),
                t.row,
            )
        })
        .collect();
    MenuLayout {
        field: Some(menu.field),
        rect,
        items,
    }
}

/// A popover `w` by `h` opened from `button`, inside `room`: over the
/// button where it fits (Studio's buttons are in the list at the content's foot),
/// under it where it does not, else as low as it fits. What it
/// holds (inset by `space.md`) starts where the button starts (`start`, for a button
/// at a line's start) or ends where it ends, kept inside `room`.
pub fn popover_rect(
    button: Rect,
    w: f64,
    h: f64,
    room: Rect,
    tokens: &Tokens,
    start: bool,
) -> Rect {
    let s = &tokens.space;
    let (top, foot) = (room.y + s.sm, room.y + room.h - s.sm);
    let below = button.y + button.h + s.xs;
    let above = button.y - s.xs - h;
    let y = if above >= top {
        above
    } else if below + h <= foot {
        below
    } else {
        (foot - h).max(top)
    };
    let left = room.x + s.sm;
    let x = if start {
        button.x - s.md
    } else {
        button.x + button.w + s.md - w
    };
    let x = x.clamp(left, (room.x + room.w - s.sm - w).max(left));
    Rect::new(x, y, w, h)
}

/// A switch's track in `region` (a row's height): `layout.switch` at the region's
/// right, centered on its height.
pub(crate) fn switch_track(region: Rect, tokens: &Tokens) -> Rect {
    let [w, h] = tokens.layout.switch;
    Rect::new(
        region.x + region.w - w,
        region.y + (region.h - h) / 2.0,
        w,
        h,
    )
}

/// A switch in `region` (a row's height): its track at the region's right; on, the
/// track is the accent and the thumb sits right.
pub(crate) fn switch(p: &mut Painter<'_>, region: Rect, thumb: Thumb, hover: bool, strength: f64) {
    let tokens = p.tokens;
    let s = &tokens.space;
    let track = switch_track(region, tokens);
    let h = track.h;
    let whole = p.alpha;
    p.alpha = whole * strength;
    // The accent comes in as the thumb travels to on, and goes as it leaves:
    // one track, its color following the thumb.
    let on = thumb.at.clamp(0.0, 1.0);
    if on < 1.0 {
        p.ground("switch", track, h / 2.0, hover);
    }
    if on > 0.0 {
        p.fill("switch on", track, h / 2.0, Ink::Accent, on);
    }
    let d = h - s.xs;
    let (off_x, on_x) = (track.x + h / 2.0, track.x + track.w - h / 2.0);
    let cx = off_x + (on_x - off_x) * thumb.at;
    // Pressed, it stretches toward where it will go, its far edge staying put.
    let reach = d * tokens.motion.touch.stretch * thumb.press.max(0.0);
    let toward = if thumb.at < 0.5 { 1.0 } else { -1.0 };
    let body = Rect::new(
        cx - d / 2.0 + if toward < 0.0 { -reach } else { 0.0 },
        track.y + (h - d) / 2.0,
        d + reach,
        d,
    );
    // Its color turns over the travel, the one over the other, so it never thins.
    if on < 1.0 {
        p.fill("switch thumb", body, d / 2.0, Ink::Secondary, 1.0);
    }
    // It turns quickly mid-way rather than across the whole travel, so it stands
    // out from the track, which turns across it.
    let [from, to] = tokens.motion.touch.turn;
    let turned = ((on - from) / (to - from)).clamp(0.0, 1.0);
    let turned = turned * turned * (3.0 - 2.0 * turned);
    if turned > 0.0 {
        p.fill("switch thumb on", body, d / 2.0, Ink::OnAccent, turned);
    }
    p.alpha = whole;
}

/// Where a switch's thumb is and how pressed.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Thumb {
    /// 0 off, 1 on; between while it glides (a spring, so just past either end as it
    /// lands).
    pub at: f64,
    /// Pressed in, 0 to 1.
    pub press: f64,
}

impl Thumb {
    /// `target`'s thumb at `now`, read from `app`: gliding if its setting just
    /// turned, else resting where `on` puts it; and how pressed it is, which with
    /// reduced motion is never: its stretch is a change of size.
    pub(crate) fn of(
        app: &crate::app::App,
        target: crate::view::Target,
        on: bool,
        now: glint_core::clock::Timestamp,
    ) -> Self {
        Self {
            at: app
                .flips
                .at(&target, now)
                .unwrap_or(f64::from(u8::from(on))),
            press: if app.reduced {
                0.0
            } else {
                app.touch.felt(target, now).press
            },
        }
    }
}

/// One part of a segmented control.
pub(crate) struct Segment<'a> {
    /// Where it is.
    pub rect: Rect,
    /// What it says.
    pub word: &'a str,
    /// Chosen.
    pub on: bool,
    /// Under the pointer.
    pub hover: bool,
}

/// A segmented control: one ground for every part, an accent pill on the chosen
/// one. With a `drop` the pill is a drop of glass on its way to it, and
/// a part's word reads on the accent while the drop's front covers it.
pub(crate) fn segments(
    p: &mut Painter<'_>,
    parts: &[Segment<'_>],
    strength: f64,
    drop: Option<crate::liquid::Drop>,
) {
    let tokens = p.tokens;
    let s = &tokens.space;
    let (Some(first), Some(last)) = (parts.first(), parts.last()) else {
        return;
    };
    let whole = p.alpha;
    p.alpha = whole * strength;
    let ground = Rect::new(
        first.rect.x,
        first.rect.y,
        last.rect.x + last.rect.w - first.rect.x,
        first.rect.h,
    );
    let radius = tokens.shape.radius_sm;
    p.ground("segments", ground, radius, false);
    let inner = |r: Rect| Rect::new(r.x + s.xs / 2.0, r.y + s.xs / 2.0, r.w - s.xs, r.h - s.xs);
    let places: Vec<Rect> = parts.iter().map(|part| inner(part.rect)).collect();
    let small = tokens.shape.radius_xs;
    // Which parts read on the accent: the chosen one, or those the drop's front covers.
    let mut lit: Vec<bool> = parts.iter().map(|part| part.on).collect();
    match drop {
        Some(crate::liquid::Drop::Span(back, front)) => {
            use glint_ui::pill::{along, liquid};
            if let Some(r) = liquid(&places, (back, front), tokens) {
                p.fill("segment on", r, small, Ink::Accent, 1.0);
            }
            if let Some(f) = along(&places, front) {
                let (cx, _) = f.center();
                for (on, place) in lit.iter_mut().zip(&places) {
                    *on = (cx - place.center().0).abs() < place.w / 2.0;
                }
            }
        }
        Some(crate::liquid::Drop::Fade { from, k }) => {
            let to = parts.iter().position(|part| part.on).unwrap_or(0);
            if let Some(r) = places.get(from.round().max(0.0) as usize) {
                p.fill("segment on", *r, small, Ink::Accent, 1.0 - k);
            }
            if let Some(r) = places.get(to) {
                p.fill("segment on", *r, small, Ink::Accent, k);
            }
        }
        None => {}
    }
    for (i, part) in parts.iter().enumerate() {
        let inner = places[i];
        if drop.is_some() {
            if !lit[i] && part.hover {
                p.fill("segment hover", inner, small, Ink::Fill, 1.0);
            }
        } else if part.on {
            p.fill(
                "segment on",
                inner,
                tokens.shape.radius_xs,
                Ink::Accent,
                1.0,
            );
        } else if part.hover {
            p.fill(
                "segment hover",
                inner,
                tokens.shape.radius_xs,
                Ink::Fill,
                1.0,
            );
        }
        let ink = if lit[i] { Ink::OnAccent } else { Ink::Primary };
        // A word is the user's in places (a game's name): cut to its part.
        let (r, size) = (part.rect, tokens.type_.body);
        let room = (r.w - 2.0 * s.xs).max(0.0);
        let width = p.text_width(part.word, size, Weight::Medium).min(room);
        let (x, cy) = (r.x + (r.w - width) / 2.0, r.y + r.h / 2.0);
        p.text_within(
            "segment",
            part.word,
            size,
            Weight::Medium,
            x,
            cy,
            room,
            ink,
            1.0,
        );
    }
    p.alpha = whole;
}

/// A field showing `field`'s value (or what is being typed into it), with its
/// chevron at the right.
pub(crate) fn field(p: &mut Painter<'_>, app: &App, field: Field, r: Rect, strength: f64) {
    let tokens = p.tokens;
    let (t, s) = (&tokens.layout, &tokens.space);
    let radius = tokens.shape.radius_sm;
    let open = app.menu.is_some_and(|m| m.field == field);
    let typing = app.typing.as_ref().filter(|ty| ty.field == field);
    let hover = matches!(app.hover, Target::Field(f) | Target::Open(f) if f == field);
    let whole = p.alpha;
    p.alpha = whole * strength;
    // The well is the whole field, its hairline included: a second line
    // over it doubled the edge.
    p.ground("field", r, radius, hover);
    if open || typing.is_some() {
        p.outline(
            "field live",
            r,
            radius,
            Ink::Accent,
            tokens.look.chosen_edge,
            t.hairline,
        );
    }
    let size = tokens.type_.body;
    let x = r.x + s.md;
    let cy = r.y + r.h / 2.0;
    // A place or size has no menu, so no chevron: its number takes the room.
    let menu = field.has_menu();
    let room = (r.w - s.md - if menu { t.row } else { s.md }).max(0.0);
    if let Some(ty) = typing {
        let width = p.text_width(&ty.text, size, Weight::Regular);
        if ty.fresh && !ty.text.is_empty() {
            p.chosen_text("field chosen text", x, cy, width, size);
        }
        p.text(
            "field text",
            &ty.text,
            size,
            Weight::Regular,
            x,
            cy,
            Ink::Primary,
            1.0,
        );
        // The caret, after what is typed.
        if !ty.fresh || ty.text.is_empty() {
            p.fill(
                "caret",
                Rect::new(x + width + 1.0, cy - size * 0.6, t.hairline, size * 1.2),
                0.0,
                Ink::Accent,
                1.0,
            );
        }
    } else {
        let value = app.field_value(field);
        let text = app.field_label(field, value);
        p.text_within(
            "field value",
            &text,
            size,
            Weight::Regular,
            x,
            cy,
            room,
            Ink::Primary,
            1.0,
        );
    }
    if menu {
        let chevron = Rect::new(r.x + r.w - t.row, r.y, t.row, r.h);
        let ink = if open { Ink::Accent } else { Ink::Secondary };
        p.icon("field chevron", Icon::Down, chevron.center(), ink, 1.0);
    }
    p.alpha = whole;
}

/// A field's menu over everything: each preset, the one set marked, the one under
/// the hand or the keys came to last lit.
pub(crate) fn menu(p: &mut Painter<'_>, app: &App, m: &MenuLayout, now: Timestamp) {
    let tokens = p.tokens;
    let (t, s) = (&tokens.layout, &tokens.space);
    let (Some(field), Some(menu)) = (m.field, app.menu) else {
        return;
    };
    p.glass_item("menu", m.rect, tokens.shape.radius_lg, Surface::Menu);
    let value = app.field_value(field);
    for (i, (r, preset)) in m.items.iter().zip(menu.entries()).enumerate() {
        let light = app.line_light(Target::Pick(field, i), now);
        if light > 0.0 {
            p.fill(
                "menu lit",
                *r,
                tokens.shape.radius_sm,
                Ink::Fill,
                tokens.look.hover * light,
            );
        }
        let set = (preset - value).abs() < 1e-9;
        let ink = if set { Ink::Accent } else { Ink::Primary };
        p.text_within(
            "menu entry",
            &app.field_label(field, preset),
            tokens.type_.body,
            Weight::Regular,
            r.x + s.sm,
            r.y + r.h / 2.0,
            (r.w - s.sm - t.row).max(0.0),
            ink,
            1.0,
        );
        if set {
            p.icon(
                "menu set",
                Icon::Check,
                (r.x + r.w - t.row / 2.0, r.y + r.h / 2.0),
                Ink::Accent,
                1.0,
            );
        }
    }
}

/// A square button: a glyph, with a fill under the pointer.
pub(crate) fn button(p: &mut Painter<'_>, r: Rect, icon: Icon, hover: bool, ink: Ink) {
    let tokens = p.tokens;
    if hover {
        p.fill("button hover", r, tokens.shape.radius_sm, Ink::Fill, 1.0);
    }
    p.icon("button", icon, r.center(), ink, 1.0);
}
