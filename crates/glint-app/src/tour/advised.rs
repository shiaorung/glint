//! The settings the welcome recommends: what this PC is made of, and each change with
//! its reason, or the controls that change it. Pure layout and drawing.

use glint_core::clock::Timestamp;
use glint_core::tokens::Tokens;
use glint_ui::icons::Icon;
use glint_ui::scene::{Ink, Rect, Surface};
use glint_ui::strings;
use glint_ui::text::Weight;

use super::stage::{WelcomeLayout, come, words};
use crate::app::App;
use crate::view::{Painter, Target};
use crate::widgets::{self, Segment};

/// `row` cut into `n` equal answers in the control column at its right.
fn cut(row: Rect, n: usize, tokens: &Tokens) -> Vec<Rect> {
    let t = &tokens.layout;
    let left = row.x + row.w - t.control;
    let part = t.control / n.max(1) as f64;
    let y = row.y + (row.h - t.row) / 2.0;
    (0..n)
        .map(|i| Rect::new(left + i as f64 * part, y, part, t.row))
        .collect()
}

/// The page between `top` and `foot` of a window `width` wide: its words over its card,
/// which it gives.
pub(super) fn layout(
    app: &App,
    at: &mut WelcomeLayout,
    (top, foot): (f64, f64),
    width: f64,
    tokens: &Tokens,
) -> Rect {
    let (t, s, ty) = (&tokens.layout, &tokens.space, &tokens.type_);
    let title_h = tokens.tour.words[1] * ty.line;
    let head_h = (ty.label + ty.body) * ty.line + s.lg;
    let n = app.tour.changes.len();
    let around = title_h + s.lg + 2.0 * s.xl + head_h;
    // As tall as they are at ease, less where the window is short.
    let room = foot - top - around;
    let row_h = (t.setting + s.sm).min(room / n.max(1) as f64);
    // With nothing to change the list is the line that says so.
    let list_h = if n == 0 { t.setting } else { row_h * n as f64 };
    let w = (width - 2.0 * s.xl).min(t.page);
    let y = top + (foot - top - around - list_h) / 2.0;
    let card_y = y + title_h + s.lg;
    let card = Rect::new((width - w) / 2.0, card_y, w, 2.0 * s.xl + head_h + list_h);
    let (x, inner) = (card.x + s.xl, w - 2.0 * s.xl);
    at.title = Rect::new(s.xl, y, width - 2.0 * s.xl, title_h);
    at.head = Rect::new(x, card.y + s.xl, inner, head_h);
    let first = at.head.y + head_h;
    at.rows = (0..n)
        .map(|i| Rect::new(x, first + i as f64 * row_h, inner, row_h))
        .collect();
    if app.tour.editing {
        let changes = app.tour.changes.iter().zip(&at.rows);
        at.parts = changes
            .map(|(c, row)| {
                let places = cut(*row, c.options.len(), tokens).into_iter().enumerate();
                let becomes = |i| Target::Become(c.topic, i);
                places.map(|(i, r)| (becomes(i), r)).collect()
            })
            .collect();
    }
    card
}

/// Draws the page, its card at `card`.
pub(super) fn draw(
    p: &mut Painter<'_>,
    app: &App,
    page: &WelcomeLayout,
    card: Rect,
    since: f64,
    now: Timestamp,
) {
    let t = &p.tokens.tour;
    let look = (t.words[1], Weight::Light, Ink::Primary);
    let at = page.title.center();
    words(
        p,
        "welcome title",
        strings::ADVICE,
        look,
        at,
        true,
        since,
        app.reduced,
    );
    let whole = p.alpha;
    let k = come(since, 0.12, t.word_beats, p.tokens);
    let rise = if app.reduced {
        0.0
    } else {
        (1.0 - k) * 2.0 * t.rise
    };
    p.alpha = whole * k;
    let lift = |r: Rect| Rect::new(r.x, r.y + rise, r.w, r.h);
    let radius = p.tokens.shape.radius_lens;
    p.glass_item("first run", lift(card), radius, Surface::Card);
    made_of(p, app, lift(page.head));
    let rows: Vec<Rect> = page.rows.iter().map(|r| lift(*r)).collect();
    changes(p, app, page, &rows, rise, now);
    if rows.is_empty() {
        let y = page.head.y + page.head.h + rise + p.tokens.layout.setting / 2.0;
        p.text(
            "nothing to change",
            strings::ADVICE_NONE,
            p.tokens.type_.body,
            Weight::Regular,
            page.head.x,
            y,
            Ink::Primary,
            1.0,
        );
    }
    p.alpha = whole;
}

impl App {
    /// Whether `target`'s answer is the one chosen.
    pub(crate) fn chosen_in_welcome(&self, target: Target) -> bool {
        match target {
            Target::Become(topic, i) => {
                let change = self.tour.changes.iter().find(|c| c.topic == topic);
                change.is_some_and(|c| c.chosen() == i)
            }
            _ => false,
        }
    }
}

/// `text` from the top of `r`, broken where it is too wide, at most `most` lines: the
/// last is cut short.
fn lines(p: &mut Painter<'_>, text: &str, r: Rect, size: f64, ink: Ink, most: usize) {
    let line_h = size * p.tokens.type_.line;
    let broken = crate::tooltip::wrap(text, r.w, |t| p.text_width(t, size, Weight::Regular));
    let mut from = 0;
    for (i, line) in broken.iter().take(most).enumerate() {
        let shown = if i + 1 == most { &text[from..] } else { line };
        from += line.len() + 1;
        let cy = r.y + (i as f64 + 0.5) * line_h;
        p.text_within(
            "welcome line",
            shown,
            size,
            Weight::Regular,
            r.x,
            cy,
            r.w,
            ink,
            1.0,
        );
    }
}

/// A name over what it says, in `r`, as one block about its middle.
fn name_over(p: &mut Painter<'_>, name: &str, says: (&str, Ink), r: Rect) {
    let (says, ink) = says;
    let ty = &p.tokens.type_;
    let (name_h, says_h) = (ty.body * ty.line, ty.label * ty.line);
    let wide = p.text_width(says, ty.label, Weight::Regular) > r.w;
    // A second line only where the row has the height for it.
    let most = if wide && r.h >= name_h + 2.0 * says_h {
        2
    } else {
        1
    };
    let y = r.y + (r.h - name_h - most as f64 * says_h) / 2.0;
    p.text_within(
        "welcome name",
        name,
        ty.body,
        Weight::SemiBold,
        r.x,
        y + name_h / 2.0,
        r.w,
        Ink::Primary,
        1.0,
    );
    let under = Rect::new(r.x, y + name_h, r.w, says_h);
    lines(p, says, under, ty.label, ink, most);
}

/// A row that is read: its glyph, its name and what it says.
pub(super) fn told(p: &mut Painter<'_>, icon: Icon, name: &str, says: &str, r: Rect) {
    let t = &p.tokens.layout;
    let at = (r.x + t.icon / 2.0, r.y + r.h / 2.0);
    p.icon("welcome glyph", icon, at, Ink::Accent, 1.0);
    let in_ = t.icon + p.tokens.space.lg;
    // It lies on the lights, with no panel under it.
    let says = (says, Ink::Primary);
    name_over(p, name, says, Rect::new(r.x + in_, r.y, r.w - in_, r.h));
}

/// What this PC is made of, each part under its name.
fn made_of(p: &mut Painter<'_>, app: &App, r: Rect) {
    let (ty, gap) = (&p.tokens.type_, p.tokens.space.md);
    let pc = &app.pc;
    let memory = (pc.memory_gb > 0).then(|| format!("{} {}", pc.memory_gb, strings::GIGABYTES));
    let display = app.status.as_ref().and_then(|s| s.displays.first());
    let display = display.map(|d| format!("{} {} {}", d.width, strings::TIMES, d.height));
    // The long names get the room.
    let parts = [
        (strings::GRAPHICS, crate::advice::tidy(&pc.graphics), 0.32),
        (strings::PROCESSOR, crate::advice::tidy(&pc.processor), 0.32),
        (strings::MEMORY, memory.unwrap_or_default(), 0.14),
        (strings::SOURCE_DISPLAY, display.unwrap_or_default(), 0.22),
    ];
    let mut x = r.x;
    for (name, part, share) in parts {
        let w = r.w * share;
        if part.is_empty() {
            continue;
        }
        let (name_h, part_h) = (ty.label * ty.line, ty.body * ty.line);
        p.text_within(
            "part name",
            name,
            ty.label,
            Weight::Regular,
            x,
            r.y + name_h / 2.0,
            w - gap,
            Ink::Secondary,
            1.0,
        );
        p.text_within(
            "part",
            &part,
            ty.body,
            Weight::Medium,
            x,
            r.y + name_h + part_h / 2.0,
            w - gap,
            Ink::Primary,
            1.0,
        );
        x += w;
    }
}

/// The settings recommended: each with its reason, and what it was and becomes, or the
/// controls that change that.
fn changes(
    p: &mut Painter<'_>,
    app: &App,
    l: &WelcomeLayout,
    rows: &[Rect],
    rise: f64,
    now: Timestamp,
) {
    let (t, s, ty) = (&p.tokens.layout, &p.tokens.space, &p.tokens.type_);
    for ((i, c), r) in app.tour.changes.iter().enumerate().zip(rows) {
        let line = Rect::new(r.x, r.y, r.w, t.hairline);
        p.fill("change line", line, 0.0, Ink::Line, 1.0);
        let right = if app.tour.editing {
            let words: Vec<String> = c.options.iter().map(|o| c.topic.word(*o)).collect();
            answers(p, app, l, i, &words, rise, now);
            t.control
        } else {
            let to = c.topic.word(c.to);
            let was = format!("{}  {}  ", c.topic.word(c.was), strings::BECOMES);
            let to_w = p.text_width(&to, ty.body, Weight::SemiBold);
            let was_w = p.text_width(&was, ty.body, Weight::Regular);
            let (x, cy) = (r.x + r.w - to_w, r.y + r.h / 2.0);
            p.text(
                "change to",
                &to,
                ty.body,
                Weight::SemiBold,
                x,
                cy,
                Ink::Accent,
                1.0,
            );
            p.text(
                "change was",
                &was,
                ty.body,
                Weight::Regular,
                x - was_w,
                cy,
                Ink::Secondary,
                1.0,
            );
            to_w + was_w
        };
        let left = Rect::new(r.x, r.y, r.w - right - s.lg, r.h);
        name_over(p, c.topic.name(), (&c.why, Ink::Secondary), left);
    }
}

/// Row `i`'s answers, a segmented control, with the keyboard's ring while it is there.
fn answers(
    p: &mut Painter<'_>,
    app: &App,
    l: &WelcomeLayout,
    i: usize,
    named: &[String],
    rise: f64,
    now: Timestamp,
) {
    let Some(parts) = l.parts.get(i) else {
        return;
    };
    let places = parts.iter().zip(named);
    let segments: Vec<Segment<'_>> = places
        .map(|((target, r), word)| Segment {
            rect: Rect::new(r.x, r.y + rise, r.w, r.h),
            word,
            on: app.chosen_in_welcome(*target),
            hover: app.hover == *target,
        })
        .collect();
    let (Some((key, _)), Some(first), Some(last)) =
        (parts.first(), segments.first(), segments.last())
    else {
        return;
    };
    let whole = Rect::new(
        first.rect.x,
        first.rect.y,
        last.rect.x + last.rect.w - first.rect.x,
        first.rect.h,
    );
    let on = segments.iter().position(|w| w.on);
    let drop = on.map(|on| app.segmented.drop(*key, on, now, p.tokens));
    widgets::segments(p, &segments, 1.0, drop);
    if app.tour.keyed && app.tour.row == i {
        p.focus_ring(whole, p.tokens.shape.radius_sm);
    }
}
