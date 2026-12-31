//! The welcome's questions: one to a scene, each answer on its card with a picture of
//! what it means. Pure drawing.

use glint_core::clock::Timestamp;
use glint_ui::icons::Icon;
use glint_ui::scene::{Clip, Ink, Rect, Surface};
use glint_ui::text::Weight;
use glint_ui::world;

use super::stage::{WelcomeLayout, accent, come, glow, words};
use crate::advice::Question;
use crate::app::App;
use crate::view::{Painter, Target};

/// Draws the question asked, its answers, and the ring they write.
pub(super) fn draw(
    p: &mut Painter<'_>,
    app: &App,
    page: &WelcomeLayout,
    since: f64,
    now: Timestamp,
) {
    let t = &p.tokens.tour;
    let asked = app.tour.asked();
    ring(p, app, page.head, now);
    let look = (t.words[1], Weight::Light, Ink::Primary);
    let at = page.title.center();
    words(
        p,
        "welcome title",
        asked.asked(),
        look,
        at,
        true,
        since,
        app.reduced,
    );
    let chosen = app.tour.answers.chosen(asked);
    let step = p.tokens.beats(t.word_step_beats).as_secs_f64();
    let whole = p.alpha;
    for (n, (r, word)) in page.cards.iter().zip(asked.words()).enumerate() {
        let k = come(since, 0.12 + n as f64 * 1.5 * step, t.word_beats, p.tokens);
        let rise = if app.reduced {
            0.0
        } else {
            (1.0 - k) * 2.0 * t.rise
        };
        p.alpha = whole * k;
        let r = Rect::new(r.x, r.y + rise, r.w, r.h);
        let hover = app.hover == Target::Answer(asked, n);
        card(p, app, r, (asked, n), &word, (chosen == n, hover));
    }
    p.alpha = whole;
}

/// The ring of the mark, an arc for each answer given.
fn ring(p: &mut Painter<'_>, app: &App, head: Rect, now: Timestamp) {
    let [radius, width] = p.tokens.tour.ring;
    let n = Question::ALL.len() as f64;
    let center = head.center();
    let answered = app.tour.ring.value(now) / n;
    let place = Rect::centered(center.0, center.1, 2.0 * radius, 2.0 * radius);
    p.outline("answers ring", place, radius, Ink::Primary, 0.2, width);
    if answered > 0.0 {
        p.arc("answers", center, radius, width, answered, 1.0);
    }
}

/// An answer's card: its picture, and its words under it.
fn card(
    p: &mut Painter<'_>,
    app: &App,
    r: Rect,
    (asked, n): (Question, usize),
    word: &str,
    (on, hover): (bool, bool),
) {
    let (s, shape) = (&p.tokens.space, &p.tokens.shape);
    let radius = shape.radius_lg;
    p.glass_item("answer", r, radius, Surface::Card);
    if on {
        p.chosen("answer chosen", r, radius, 1.0);
    } else if hover {
        p.fill("answer hover", r, radius, Ink::Fill, 1.0);
    }
    if app.tour.keyed && on {
        p.focus_ring(r, radius);
    }
    let foot = 2.0 * s.xl;
    let pad = s.md;
    let picture = Rect::new(r.x + pad, r.y + pad, r.w - 2.0 * pad, r.h - foot - pad);
    let at = app.sky;
    let clip = p.clip.replace(Clip {
        rect: picture,
        radius: shape.radius_md,
    });
    p.fill("answer ground", picture, shape.radius_md, Ink::Well, 1.0);
    match asked {
        Question::Sent => sent(p, app, picture, n, at),
        Question::First => first(p, app, picture, n),
        Question::Moment => moment(p, app, picture, n),
        Question::When => when(p, picture, n, at),
        Question::Voice => voice(p, picture, n, at),
        Question::Review => review(p, app, picture, n, at),
    }
    p.clip = clip;
    let label = Rect::new(r.x + pad, r.y + r.h - foot, r.w - 2.0 * pad, foot);
    let size = p.tokens.type_.title;
    let ink = if on { Ink::Accent } else { Ink::Primary };
    let width = p.text_width(word, size, Weight::Medium).min(label.w);
    p.text_within(
        "answer word",
        word,
        size,
        Weight::Medium,
        label.x + (label.w - width) / 2.0,
        label.y + label.h / 2.0,
        label.w,
        ink,
        1.0,
    );
}

/// One of the made-up games' frames, `r` filled with it.
fn frame(p: &mut Painter<'_>, app: &App, r: Rect, i: usize, radius: f64, opacity: f64) {
    if let Some(picture) = app.tour.reel.get(i) {
        p.picture(false, "answer picture", r, 0.0, radius, picture, opacity);
    }
}

/// A play mark on a scrim, `size` px across.
fn play(p: &mut Painter<'_>, at: (f64, f64), size: f64) {
    let r = Rect::centered(at.0, at.1, size, size);
    p.fill("answer scrim", r, size / 2.0, Ink::Background, 0.7);
    p.icon_sized("answer play", Icon::Play, at, size * 0.5, Ink::Primary, 1.0);
}

/// Where clips go: a chat it lands in, a video page, a folder.
fn sent(p: &mut Painter<'_>, app: &App, r: Rect, n: usize, at: f64) {
    let (s, sm) = (&p.tokens.space, p.tokens.shape.radius_xs);
    let line = |p: &mut Painter<'_>, x: f64, y: f64, w: f64, k: f64| {
        p.fill(
            "answer line",
            Rect::new(x, y, w, s.xs),
            s.xs / 2.0,
            Ink::Secondary,
            k,
        );
    };
    match n {
        0 => {
            // Two messages, and the clip that has just come.
            let face = s.xl;
            let x = r.x + s.md + face + s.sm;
            let y = r.y + s.md;
            for (i, who) in [Ink::Glacier, Ink::Accent].into_iter().enumerate() {
                let y = y + i as f64 * (face + s.xs);
                let dot = Rect::new(r.x + s.md, y, face, face);
                p.fill("answer face", dot, face / 2.0, who, 0.7);
                line(p, x, y + s.xs, r.w * 0.2, 0.9);
                if i == 0 {
                    line(p, x, y + 3.0 * s.xs, r.w * 0.42, 0.45);
                }
            }
            let top = y + face + s.xs + 4.0 * s.xs;
            let h = r.y + r.h - s.sm - top;
            let pop = 0.96 + 0.04 * (at * 1.3).sin().abs();
            let clip = Rect::new(x, top, h * 16.0 / 9.0, h);
            let (cx, cy) = clip.center();
            let shown = Rect::centered(cx, cy, clip.w * pop, clip.h * pop);
            frame(p, app, shown, 1, sm, 1.0);
            play(p, shown.center(), h * 0.4);
        }
        1 => {
            let h = r.h * 0.68;
            let view = Rect::new(r.x + s.md, r.y + s.md, r.w - 2.0 * s.md, h);
            frame(p, app, view, 2, sm, 1.0);
            play(p, view.center(), h * 0.4);
            // It plays, over and over.
            let track = Rect::new(view.x, view.y + h - s.xs, view.w, s.xs);
            p.fill("answer track", track, 0.0, Ink::Background, 0.6);
            let along = (at / 7.0).fract();
            let run = Rect::new(track.x, track.y, track.w * along, track.h);
            p.fill("answer run", run, 0.0, Ink::Accent, 1.0);
            line(p, view.x, view.y + h + s.sm, r.w * 0.5, 0.9);
            line(p, view.x, view.y + h + s.sm + 2.0 * s.xs, r.w * 0.3, 0.45);
        }
        _ => {
            // A folder of them, fanned.
            let h = r.h * 0.44;
            let w = h * 16.0 / 9.0;
            let (cx, cy) = r.center();
            for (i, off) in [-1.0, 1.0, 0.0].into_iter().enumerate() {
                let x = cx + off * w * 0.26;
                let y = cy - s.md + off.abs() * s.sm;
                let one = Rect::centered(x, y, w, h);
                frame(p, app, one, 3 + i, sm, 1.0);
                p.outline("answer edge", one, sm, Ink::Line, 1.0, 1.0);
            }
            let icon = (cx, r.y + r.h - s.xl);
            let ground = Rect::centered(icon.0, icon.1, 2.0 * s.xl, 1.5 * s.xl);
            p.fill("answer scrim", ground, 0.75 * s.xl, Ink::Background, 0.8);
            p.icon("answer glyph", Icon::Folder, icon, Ink::Accent, 1.0);
        }
    }
}

/// What matters most: the same frame plain, better and best, and how much of the
/// graphics card is left to the game.
fn first(p: &mut Painter<'_>, app: &App, r: Rect, n: usize) {
    let s = &p.tokens.space;
    let at = super::REEL_PLAIN + n;
    frame(p, app, r, at, p.tokens.shape.radius_md, 1.0);
    let foot = Rect::new(r.x, r.y + r.h - 2.2 * s.xl, r.w, 2.2 * s.xl);
    p.fill("answer scrim", foot, 0.0, Ink::Background, 0.72);
    let (frames, picture) = [(1.0, 0.4), (0.8, 0.75), (0.6, 1.0)][n.min(2)];
    let bars = [(Icon::Gauge, frames), (Icon::Image, picture)];
    for (i, (icon, share)) in bars.into_iter().enumerate() {
        let cy = foot.y + s.lg + i as f64 * 1.05 * s.lg;
        p.icon_sized(
            "answer glyph",
            icon,
            (r.x + s.lg, cy),
            s.md,
            Ink::Primary,
            1.0,
        );
        let x = r.x + s.lg + s.md;
        let bar = Rect::new(x, cy - s.xs / 2.0, r.x + r.w - s.md - x, s.xs);
        p.fill("answer track", bar, s.xs / 2.0, Ink::Line, 1.0);
        let run = Rect::new(bar.x, bar.y, bar.w * share, bar.h);
        p.fill("answer run", run, s.xs / 2.0, Ink::Accent, 1.0);
    }
}

/// How long a moment is: a ring round it, whole at the longest.
fn moment(p: &mut Painter<'_>, app: &App, r: Rect, n: usize) {
    let (cx, cy) = r.center();
    let radius = r.h * 0.38;
    let side = 2.0 * (radius - p.tokens.space.sm);
    let inner = Rect::centered(cx, cy, side, side);
    let was = std::mem::replace(&mut p.uv, [0.22, 0.0, 0.78, 1.0]);
    frame(p, app, inner, n, side / 2.0, 0.55);
    p.uv = was;
    let ring = Rect::centered(cx, cy, 2.0 * radius, 2.0 * radius);
    p.outline(
        "answer ring",
        ring,
        radius,
        Ink::Line,
        1.0,
        p.tokens.space.xs,
    );
    let share = [0.125, 0.25, 0.5, 1.0][n.min(3)];
    p.arc(
        "answer arc",
        (cx, cy),
        radius,
        p.tokens.space.xs,
        share,
        1.0,
    );
}

/// When the keys are pressed: the sound of a moment, the press, and what is kept.
fn when(p: &mut Painter<'_>, r: Rect, n: usize, at: f64) {
    let s = &p.tokens.space;
    let (left, width) = (r.x + s.md, r.w - 2.0 * s.md);
    let cy = r.y + r.h * 0.5;
    let count = 34;
    let cell = width / f64::from(count);
    // The moment is where it is loudest.
    let loud = |u: f64| 0.12 + 0.88 * (-((u - 0.5) / 0.13).powi(2)).exp();
    let (press, kept) = if n == 0 {
        (0.78, (0.12, 0.78))
    } else {
        (0.5, (0.12, 0.88))
    };
    let area = Rect::new(
        left + kept.0 * width,
        r.y + r.h * 0.18,
        (kept.1 - kept.0) * width,
        r.h * 0.64,
    );
    p.chosen("answer kept", area, p.tokens.shape.radius_xs, 1.0);
    for i in 0..count {
        let u = (f64::from(i) + 0.5) / f64::from(count);
        let grain = 0.6 + 0.4 * (f64::from(i) * 2.4 + at * 2.0).sin();
        let h = (r.h * 0.5 * loud(u) * grain).max(s.xs / 2.0);
        let bar = Rect::centered(left + u * width, cy, cell * 0.5, h);
        let inside = u >= kept.0 && u <= kept.1;
        let ink = if inside { Ink::Accent } else { Ink::Secondary };
        p.fill(
            "answer wave",
            bar,
            cell * 0.25,
            ink,
            if inside { 1.0 } else { 0.4 },
        );
    }
    let x = left + press * width;
    let line = Rect::new(x - 0.75, r.y + s.sm, 1.5, r.h - 2.0 * s.sm);
    p.fill("answer press", line, 0.75, Ink::Primary, 1.0);
    let top = (x, r.y + s.lg);
    let mint = accent(p);
    glow(p, top, s.xl, mint, 0.45);
    p.glint_mark("answer star", top, s.lg, Ink::Primary, 1.0);
}

/// Whose voices are in them: a lane of sound for each.
fn voice(p: &mut Painter<'_>, r: Rect, n: usize, at: f64) {
    let s = &p.tokens.space;
    let lanes = [Icon::Gamepad, Icon::Mic, Icon::Discord];
    let h = r.h / 3.6;
    let top = r.y + (r.h - 3.0 * h) / 2.0;
    for (lane, icon) in lanes.into_iter().enumerate() {
        let on = lane <= n;
        let cy = top + (lane as f64 + 0.5) * h;
        let ink = if on { Ink::Accent } else { Ink::Secondary };
        let k = if on { 1.0 } else { 0.35 };
        p.icon_sized("answer glyph", icon, (r.x + s.xl, cy), s.lg, ink, k);
        let left = r.x + s.xl + s.lg;
        let width = r.x + r.w - s.md - left;
        let count = 26;
        let cell = width / f64::from(count);
        for i in 0..count {
            let u = f64::from(i) + lane as f64 * 9.0;
            let loud = match lane {
                0 => 0.55 + 0.45 * (u * 0.9 + at * 3.0).sin() * (u * 0.31 - at).cos(),
                1 => ((u * 0.42 - at * 1.6).sin()).max(0.0),
                _ => ((u * 0.36 + at * 1.2).cos()).max(0.0),
            };
            let tall = if on { h * 0.62 * loud.abs() } else { 0.0 };
            let x = left + (f64::from(i) + 0.5) * cell;
            let bar = Rect::centered(x, cy, cell * 0.5, tall.max(s.xs / 2.0));
            p.fill("answer wave", bar, cell * 0.25, ink, k);
        }
    }
}

/// Whether to look back after a game: its clips come up one by one, or the window waits.
fn review(p: &mut Painter<'_>, app: &App, r: Rect, n: usize, at: f64) {
    let (s, sm) = (&p.tokens.space, p.tokens.shape.radius_xs);
    let (cx, cy) = r.center();
    if n > 0 {
        // The shelf, as it always is.
        let gap = s.sm;
        let w = (r.w - 2.0 * s.md - 2.0 * gap) / 3.0;
        let h = w * 9.0 / 16.0;
        for i in 0..6 {
            let (col, row) = (f64::from(i % 3), f64::from(i / 3));
            let x = r.x + s.md + col * (w + gap);
            let y = cy - h - gap / 2.0 + row * (h + gap);
            frame(p, app, Rect::new(x, y, w, h), i as usize, sm, 0.85);
        }
        return;
    }
    let h = r.h * 0.62;
    let w = h * 16.0 / 9.0;
    // Each stays a while, then the next slides over it.
    let turn = at / 2.6;
    let (i, k) = (turn.floor() as usize, turn.fract());
    let slide = p.tokens.ease(glint_core::tokens::EasingName::InOut);
    let k = slide.ease(((k - 0.75) / 0.25).clamp(0.0, 1.0));
    let k = if app.reduced { 0.0 } else { k };
    for (which, off) in [(i, -k), (i + 1, 1.0 - k)] {
        let one = Rect::centered(cx + off * (w + s.lg), cy - s.sm, w, h);
        let near = 1.0 - 0.5 * off.abs();
        frame(p, app, one, which % world::Game::ALL.len(), sm, near);
        p.outline("answer edge", one, sm, Ink::Line, near, 1.0);
    }
    for dot in 0..3 {
        let on = dot == i % 3;
        let x = cx + (dot as f64 - 1.0) * s.md;
        let one = Rect::centered(x, r.y + r.h - s.md, s.xs, s.xs);
        let ink = if on { Ink::Accent } else { Ink::Secondary };
        p.fill("answer dot", one, s.xs / 2.0, ink, 1.0);
    }
}
