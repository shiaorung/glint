//! The guide: the made-up game and the seconds kept from it, Glint over the lights and
//! the friend a clip is sent to, the note that says what to try, a chapter's name on the
//! lights alone, and the last scene. Pure layout and drawing.

use glint_core::clock::Timestamp;
use glint_core::config::Overlay;
use glint_core::ipc::HotkeyAction;
use glint_core::tokens::{Theme, Tokens};
use glint_ui::icons::Icon;
use glint_ui::scene::{Ink, Inset, IntroPart, Item, Rect, Surface};
use glint_ui::strings;
use glint_ui::text::{Fonts, Weight};
use glint_ui::welcome::{Mark, MarkLook};

use super::note::Note;
use super::practice::{APART, KEPT};
use super::stage::{Places, WelcomeLayout, accent, call, caps, come, glow, sentence, words};
use super::steps::{Chapter, Do, STEPS, Setting};
use super::walk::Walk;
use crate::app::App;
use crate::presence::{Open, Slot};
use crate::system::{HOTKEYS, combo};
use crate::view::{Painter, Target};

/// The keys the guide shows after the save keys, by their names.
const KEYS: [(HotkeyAction, &str); 4] = [
    (HotkeyAction::SaveSecondary, strings::LONGER),
    (HotkeyAction::Screenshot, strings::SCREENSHOT),
    (HotkeyAction::Marker, strings::MARKER),
    (HotkeyAction::Retarget, strings::RETARGET),
];

/// What of the page is there at the step shown, and where its button is at the end.
pub(super) fn layout(
    app: &App,
    at: &mut WelcomeLayout,
    confirm: &mut Rect,
    size: (f64, f64),
    tokens: &Tokens,
) {
    let Some(walk) = app.tour.walk.as_deref() else {
        return;
    };
    let step = walk.step();
    let note = walk.note(size, tokens);
    let [back, on] = note.buttons;
    (at.back, at.skip, *confirm) = (Some(back), Some(note.skip), on);
    at.chapters = note.chapters(tokens);
    at.note = Some(note);
    let strip = tokens.layout.tab_bar;
    let under = Rect::new(0.0, strip, size.0, size.1 - strip);
    at.apart = walk.apart.then_some(under);
    // Until then the window has its own buttons.
    at.live = step.setting.in_app() && walk.practice.closed.is_none() && !walk.apart;
    at.press = walk.waits();
    if step.setting == Setting::End {
        // Alone under the last words.
        at.chapters.clear();
        (at.note, at.skip) = (None, None);
        let l = &tokens.layout;
        let y = size.1 - tokens.space.xl - l.row;
        let left = size.0 / 2.0 - l.step_button - tokens.space.sm / 2.0;
        at.back = Some(Rect::new(left, y, l.step_button, l.row));
        *confirm = Rect::new(
            left + l.step_button + tokens.space.sm,
            y,
            l.step_button,
            l.row,
        );
        let words = tokens.tour.words[0] * tokens.type_.line;
        at.title = Rect::new(0.0, size.1 * 0.34 + tokens.tour.mark[1], size.0, words);
        at.head = Rect::new(0.0, at.title.y + words + tokens.space.sm, size.0, l.row);
    }
}

/// How far the app shows at `now`, 0 to 1, and how far the made-up game does: as the
/// guide ends they are gone before its lights go.
pub(crate) fn shown(app: &App, now: Timestamp, tokens: &Tokens) -> [f64; 2] {
    let Some(walk) = app.tour.walk.as_deref() else {
        return [0.0; 2];
    };
    let ended = app.tour.turned.filter(|_| app.first_run.is_none());
    let gone = ended.map_or(0.0, |at| {
        let since = now.saturating_since(at).as_secs_f64();
        come(since, 0.0, tokens.tour.cover_beats / 2.0, tokens)
    });
    walk.shown(now).map(|k| k * (1.0 - gone))
}

/// The windows drawn within this one: Glint itself, over all of it, and the overlay
/// over the game.
pub(crate) fn insets(
    app: &App,
    now: Timestamp,
    tokens: &Tokens,
    theme: Theme,
    scale: f32,
    fonts: &mut Fonts,
) -> Vec<Inset> {
    let Some(walk) = app.tour.walk.as_deref() else {
        return Vec::new();
    };
    let size = app.tour.size;
    let places = Places::new(size, tokens);
    let mut out = Vec::new();
    let [copy, game] = shown(app, now, tokens);
    if copy > 0.0 {
        let within = places.shown(walk.away);
        let layout = walk.practice.layout(tokens);
        let mut scene = crate::view::view(
            &walk.practice.app,
            &layout,
            now,
            tokens,
            theme,
            scale,
            fonts,
        );
        let items = scene.items.iter_mut().chain(&mut scene.backdrop);
        items.for_each(|i| i.fade(copy));
        out.push(Inset {
            scene,
            x: within.x,
            y: within.y,
            scale: within.w / size.0.max(1.0),
            within,
        });
    }
    if game > 0.0 {
        let settings = Overlay::default();
        let k = places.game.w / tokens.tour.screen;
        let board = &walk.practice.board;
        if let Some(mut scene) = board.scene(now, tokens, &settings, scale * k as f32, fonts) {
            scene.items.iter_mut().for_each(|i| i.fade(game));
            let g = places.game;
            out.push(Inset {
                x: g.x + g.w - scene.width * k,
                y: g.y,
                scale: k,
                within: g,
                scene,
            });
        }
    }
    out
}

/// What lies under Glint, so it reads over the lights: a dark ground.
pub(crate) fn ground(p: &mut Painter<'_>, app: &App, now: Timestamp) {
    let Some(walk) = app.tour.walk.as_deref() else {
        return;
    };
    let places = Places::new(app.tour.size, p.tokens);
    let [copy, _] = shown(app, now, p.tokens);
    if copy > 0.0 {
        let r = places.shown(walk.away);
        p.backdrop.push(Item::Fill {
            id: "copy ground",
            rect: r,
            radius: 0.0,
            ink: Ink::Background,
            opacity: p.tokens.tour.ground * copy,
            stroke: 0.0,
            turn: None,
        });
    }
}

/// Draws the guide at the step shown.
pub(super) fn draw(p: &mut Painter<'_>, app: &App, page: &WelcomeLayout, now: Timestamp) {
    let Some(walk) = app.tour.walk.as_deref() else {
        return;
    };
    let places = page.places;
    let step = walk.step();
    let since = now.saturating_since(walk.began).as_secs_f64();
    let whole = p.alpha;
    let [copy, game] = walk.shown(now);
    if game > 0.0 {
        p.alpha = whole * game;
        play(p, app, walk, &places, now);
    }
    if copy > 0.0 && walk.away > 0.0 {
        p.alpha = whole * copy;
        let r = places.shown(walk.away);
        p.lit_edge("copy edge", r, 0.0);
        let hairline = p.tokens.layout.hairline;
        p.outline("copy edge", r, 0.0, Ink::Line, 1.0, hairline);
    }
    p.alpha = whole;
    chat(p, app, walk, &places, now);
    if step.setting == Setting::End {
        end(p, app, walk, page, since);
        return;
    }
    if let Some(r) = walk.target(p.tokens) {
        p.alpha = whole * copy;
        call(p, app, r, since);
    }
    p.alpha = whole;
    chapter(p, app, walk, &places, now);
    p.alpha = whole;
    if let Some(at) = &page.note {
        let ((dx, dy), alpha) = ((p.dx, p.dy), p.alpha);
        carry(p, app, now);
        note(p, app, walk, (at, &page.chapters), now);
        (p.dx, p.dy, p.alpha) = (dx, dy, alpha);
    }
}

/// What is drawn next goes with the note: as far from its place as it is yet, and there
/// as far as it is.
pub(super) fn carry(p: &mut Painter<'_>, app: &App, now: Timestamp) {
    let Some(walk) = app.tour.walk.as_deref() else {
        return;
    };
    p.alpha *= 1.0 - walk.veil;
    let (dx, dy) = walk.gliding(now);
    (p.dx, p.dy) = (p.dx + dx, p.dy + dy);
}

/// The name of the chapter that comes, on the lights alone.
fn chapter(p: &mut Painter<'_>, app: &App, walk: &Walk, places: &Places, now: Timestamp) {
    // Not over the app as it goes and comes.
    let clear = 2.0 * walk.veil - 1.0;
    if clear <= 0.0 {
        return;
    }
    p.alpha *= clear;
    let t = &p.tokens.tour;
    let (x, y) = places.chapter;
    let since = walk.parting(now);
    let look = (t.words[0], Weight::Light, Ink::Primary);
    let name = walk.step().chapter.name();
    let at = (x, y + t.star + t.words[0]);
    words(p, "chapter name", name, look, at, true, since, app.reduced);
}

/// The game, and under it the seconds kept from it; the keys that save them are told of
/// over it.
fn play(p: &mut Painter<'_>, app: &App, walk: &Walk, places: &Places, now: Timestamp) {
    let radius = p.tokens.shape.radius_md;
    let g = places.game;
    if let Some(picture) = &walk.practice.game {
        p.picture(true, "game", g, 0.0, 0.0, picture, 1.0);
        p.lit_edge("game edge", g, 0.0);
    }
    let setting = walk.step().setting;
    if setting == Setting::Keys {
        let since = now.saturating_since(walk.began).as_secs_f64();
        keys(p, walk, g, since);
    }
    if walk.practice.closed.is_some() {
        tray(p, app, places.tray, walk.away);
    } else {
        strip(p, app, walk, places, radius / 2.0, now);
    }
}

/// The last seconds, the newest under the game's right end, going left until they are
/// let go. The save keys gather them into one clip.
fn strip(
    p: &mut Painter<'_>,
    app: &App,
    walk: &Walk,
    places: &Places,
    radius: f64,
    now: Timestamp,
) {
    let r = places.strip;
    let cell = (r.w + p.tokens.space.sm) / KEPT as f64;
    let w = cell - p.tokens.space.sm;
    let practice = &walk.practice;
    let long = p.tokens.beats(p.tokens.tour.held_beats).as_secs_f64();
    let gathered = practice.caught.map(|at| {
        let since = now.saturating_since(at).as_secs_f64();
        let k = come(since, 0.0, p.tokens.tiers.rare.max_beats, p.tokens);
        let back = come(since, long - 0.4, 0.75, p.tokens);
        (k * (1.0 - back), back, since < long)
    });
    let (k, held) = gathered.map_or((0.0, false), |(k, _, held)| (k, held));
    // Held still while they are gathered.
    let t = practice.played(if held {
        practice.caught.unwrap_or(now)
    } else {
        now
    });
    let whole = p.alpha;
    let middle = Rect::centered(r.center().0, r.center().1, w * 1.25, r.h * 1.25);
    for (second, picture) in &practice.past {
        let age = t / APART - *second as f64;
        let x = r.x + r.w - age * cell;
        let from = Rect::new(x, r.y, w, r.h);
        // The oldest go; the newest come out of the game.
        let edge = ((x - r.x) / cell + 1.0).clamp(0.0, 1.0) * age.clamp(0.0, 1.0);
        let mix = |a: f64, b: f64| a + (b - a) * k;
        let to = Rect::new(
            mix(from.x, middle.x),
            mix(from.y, middle.y),
            mix(from.w, middle.w),
            mix(from.h, middle.h),
        );
        p.alpha = whole * edge.max(k);
        p.picture(false, "past", to, 0.0, radius, picture, 1.0);
        p.outline(
            "past edge",
            to,
            radius,
            Ink::Line,
            1.0,
            p.tokens.layout.hairline,
        );
    }
    if k > 0.0 {
        p.alpha = whole * k;
        let mint = accent(p);
        glow(p, middle.center(), middle.w, mint, 0.45);
        p.outline(
            "caught edge",
            middle,
            radius,
            Ink::Accent,
            1.0,
            p.tokens.layout.focus,
        );
        let seconds = app.config.save.seconds;
        let length = format!("{}:{:02}", seconds / 60, seconds % 60);
        let chip = Rect::new(
            middle.x + middle.w - 2.0 * p.tokens.layout.icon - p.tokens.space.xs,
            middle.y + middle.h - p.tokens.layout.icon - p.tokens.space.xs,
            2.0 * p.tokens.layout.icon,
            p.tokens.layout.icon,
        );
        p.fill("caught length ground", chip, radius, Ink::Background, 0.8);
        let size = p.tokens.type_.label;
        p.centered_sized("caught length", &length, chip, size, Ink::Primary);
    }
    p.alpha = whole;
}

/// The other keys, each with what it does, over the game.
fn keys(p: &mut Painter<'_>, walk: &Walk, g: Rect, since: f64) {
    let (l, s) = (&p.tokens.layout, &p.tokens.space);
    p.fill("game scrim", g, 0.0, Ink::Background, 0.72);
    let row = (l.setting + s.sm).min(g.h / (KEYS.len() + 1) as f64);
    let w = (g.w * 0.62).max(l.control * 1.6);
    let left = g.x + (g.w - w) / 2.0;
    let top = g.y + (g.h - row * KEYS.len() as f64) / 2.0;
    let whole = p.alpha;
    let step = p.tokens.beats(p.tokens.tour.word_step_beats).as_secs_f64();
    let hotkeys = &walk.practice.app.config.hotkeys;
    for (i, (action, name)) in KEYS.into_iter().enumerate() {
        let k = come(
            since,
            i as f64 * 2.0 * step,
            p.tokens.tour.word_beats,
            p.tokens,
        );
        p.alpha = whole * k;
        let cy = top + (i as f64 + 0.5) * row;
        let place = HOTKEYS.iter().position(|(a, _)| *a == action).unwrap_or(0);
        p.icon("key glyph", HOTKEYS[place].1, (left, cy), Ink::Accent, 1.0);
        let size = p.tokens.type_.title;
        p.text(
            "key name",
            name,
            size,
            Weight::Medium,
            left + l.icon + s.md,
            cy,
            Ink::Primary,
            1.0,
        );
        let keys = combo(hotkeys, place);
        let middle = (left + w - l.control / 2.0, cy);
        caps(p, keys, middle, row * 0.66, (false, 0.0, Ink::Primary));
    }
    p.alpha = whole;
}

/// Glint's icon by the clock, once its window has gone there.
fn tray(p: &mut Painter<'_>, app: &App, r: Rect, k: f64) {
    let whole = p.alpha;
    p.alpha = whole * k;
    p.glass_item("tray", r, r.h / 2.0, Surface::Card);
    let at = (r.x + r.h * 0.6, r.y + r.h / 2.0);
    let side = p.tokens.layout.icon;
    if k >= 1.0 {
        let breath = 0.5 + 0.5 * (app.sky * 1.7).sin();
        let mint = accent(p);
        glow(p, at, r.h, mint, 0.55 * breath);
    }
    p.glint_mark("tray glint", at, side, Ink::Accent, 1.0);
    let size = p.tokens.type_.label;
    let clock = "20:41";
    let width = p.text_width(clock, size, Weight::Medium);
    let x = r.x + r.w - r.h * 0.45 - width;
    p.text(
        "tray clock",
        clock,
        size,
        Weight::Medium,
        x,
        at.1,
        Ink::Primary,
        1.0,
    );
    p.alpha = whole;
}

/// The friend a clip is dropped to, while there is one to drop it to; and the clip in
/// the hand.
fn chat(p: &mut Painter<'_>, app: &App, walk: &Walk, places: &Places, now: Timestamp) {
    let k = walk.friend.value(now);
    let whole = p.alpha;
    let s = &p.tokens.space;
    let picture = walk.carried_picture();
    if k > 0.0 {
        let r = places.chat;
        p.alpha = whole * k;
        let slide = if app.reduced { 0.0 } else { (1.0 - k) * s.xl };
        let r = Rect::new(r.x + slide, r.y, r.w, r.h);
        let radius = p.tokens.shape.radius_lg;
        p.glass_item("chat", r, radius, Surface::Card);
        let carried = !walk.practice.carried.is_empty();
        if carried {
            p.chosen("chat open", r, radius, 1.0);
        }
        let face = 1.25 * s.lg;
        let bar = |p: &mut Painter<'_>, x: f64, y: f64, w: f64, k: f64| {
            p.fill(
                "chat line",
                Rect::new(x, y, w, s.xs),
                s.xs / 2.0,
                Ink::Secondary,
                k,
            );
        };
        let icon = (r.x + r.w / 2.0, r.y + s.lg + s.xs);
        p.icon("chat glyph", Icon::Discord, icon, Ink::Secondary, 1.0);
        for i in 0..2 {
            let y = r.y + 3.0 * s.lg + f64::from(i) * (face + s.md);
            let dot = Rect::new(r.x + s.md, y, face, face);
            let ink = if i == 0 { Ink::Glacier } else { Ink::Accent };
            p.fill("chat face", dot, face / 2.0, ink, 0.7);
            let x = dot.x + face + s.sm;
            let room = r.x + r.w - s.md - x;
            bar(p, x, y + s.xs, room * (0.5 + 0.1 * f64::from(i)), 0.9);
            bar(
                p,
                x,
                y + s.xs + s.sm,
                room * (0.95 - 0.2 * f64::from(i)),
                0.45,
            );
        }
        // What was dropped is there at once, and settles.
        if let (Some(at), Some(picture)) = (walk.practice.sent, &picture) {
            let since = now.saturating_since(at).as_secs_f64();
            let k = come(since, 0.0, 0.75, p.tokens);
            let w = r.w - 2.0 * s.md;
            let h = w * 9.0 / 16.0;
            let y = r.y + 3.0 * s.lg + 2.0 * (face + s.md);
            let grow = if app.reduced { 1.0 } else { 0.8 + 0.2 * k };
            let (cx, cy) = (r.x + r.w / 2.0, y + h / 2.0);
            let one = Rect::centered(cx, cy, w * grow, h * grow);
            let was = p.alpha;
            p.alpha = was * k;
            let sm = p.tokens.shape.radius_xs;
            p.picture(false, "chat clip", one, 0.0, sm, picture, 1.0);
            p.outline("chat clip edge", one, sm, Ink::Accent, 1.0, 1.0);
            p.icon("chat play", Icon::Play, (cx, cy), Ink::Primary, 1.0);
            p.alpha = was;
        }
    }
    p.alpha = whole;
    if let Some(picture) = picture.filter(|_| !walk.practice.carried.is_empty()) {
        let star = app.tour.star.at(now, p.tokens);
        let (x, y) = walk.carrier(app.pointer).unwrap_or(star);
        let w = places.chat.w.max(p.tokens.layout.control / 2.0);
        // By the hand, and within the window.
        let left = (x + s.sm).min(app.tour.size.0 - s.sm - w);
        let r = Rect::new(left, y + s.sm, w, w * 9.0 / 16.0);
        let sm = p.tokens.shape.radius_sm;
        p.shadow("carried shadow", r, sm);
        p.picture(false, "carried", r, 0.0, sm, &picture, 0.92);
        p.outline("carried edge", r, sm, Ink::Accent, 1.0, 1.0);
    }
}

/// The note: the chapters, what to try, and the save keys while they are what is tried.
fn note(
    p: &mut Painter<'_>,
    app: &App,
    walk: &Walk,
    (at, chapters): (&Note, &[Rect]),
    now: Timestamp,
) {
    let (t, s) = (&p.tokens.tour, &p.tokens.space);
    // In the app it is over what is drawn there, as a menu is.
    let surface = if at.wide {
        Surface::Card
    } else {
        Surface::Menu
    };
    p.glass_item("guide note", at.rect, p.tokens.shape.radius_lens, surface);
    let step = walk.step();
    let since = now.saturating_since(walk.began).as_secs_f64();
    for (chapter, r) in Chapter::ALL.into_iter().zip(chapters) {
        let on = chapter == step.chapter;
        let first = chapter.first();
        let count = STEPS.iter().filter(|s| s.chapter == chapter).count();
        // The step under way counts as it is done.
        let gone = walk.at.saturating_sub(first).min(count);
        let gone = gone as f64 + f64::from(on && walk.done.is_some());
        let share = (gone / count.max(1) as f64).min(1.0);
        let hover = app.hover == Target::Chapter(chapter);
        let ink = if on || hover {
            Ink::Primary
        } else {
            Ink::Secondary
        };
        let size = p.tokens.type_.label;
        if at.wide {
            p.text(
                "chapter",
                chapter.name(),
                size,
                if on { Weight::SemiBold } else { Weight::Medium },
                r.x,
                r.y + r.h * 0.42,
                ink,
                1.0,
            );
        }
        let down = if at.wide { 0.84 } else { 0.5 };
        let bar = Rect::new(r.x, r.y + r.h * down, r.w - s.sm, s.xs / 2.0);
        let line = if hover { Ink::Secondary } else { Ink::Line };
        p.fill("chapter bar", bar, bar.h / 2.0, line, 1.0);
        if share > 0.0 {
            let run = Rect::new(bar.x, bar.y, bar.w * share, bar.h);
            p.fill("chapter run", run, bar.h / 2.0, Ink::Accent, 1.0);
        }
    }
    let press = step.acts.iter().any(|a| matches!(a, Do::Press));
    // The words before these go as these come.
    let start = p.len();
    let look = (t.words[2], Weight::Light, Ink::Primary);
    let title = at.words.y + t.words[2] * p.tokens.type_.line / 2.0;
    words(
        p,
        "guide title",
        step.words,
        look,
        (at.words.x, title),
        false,
        since,
        app.reduced,
    );
    let k = come(since, 0.2, t.word_beats, p.tokens);
    let mut under = at.words;
    under.y += t.words[2] * p.tokens.type_.line + s.xs / 2.0;
    if press {
        under.w -= at.keys.w + s.lg;
    }
    let says = step
        .says
        .replace("{}", &app.config.save.seconds.to_string());
    sentence(p, &says, under, (false, 2), k);
    p.present(
        start,
        Slot::Words,
        Some(Open::Words(walk.at)),
        &app.presence,
        now,
    );
    if press {
        let whole = p.alpha;
        p.alpha = whole * come(since, 0.3, t.word_beats, p.tokens);
        let r = at.keys;
        let height = (r.h * 0.7).min(p.tokens.layout.setting);
        let down = walk.practice.caught.map_or(0.0, |at| {
            let since = now.saturating_since(at).as_secs_f64();
            1.0 - come(since, 0.0, 0.5, p.tokens)
        });
        let live = walk.done.is_none();
        let ink = Ink::Primary;
        caps(p, &app.hotkey, r.center(), height, (live, down, ink));
        if live {
            call(p, app, r, since);
        }
        p.alpha = whole;
    }
}

/// The way out of the guide, quieter than its buttons.
pub(super) fn skip(p: &mut Painter<'_>, r: Rect, hover: bool) {
    let ink = if hover {
        p.fill("skip hover", r, r.h / 2.0, Ink::Fill, 1.0);
        Ink::Primary
    } else {
        Ink::Secondary
    };
    let size = p.tokens.type_.body;
    p.centered_sized("skip word", strings::SKIP_TUTORIAL, r, size, ink);
}

/// The last scene: the clips light up round the mark, and it is time to play.
fn end(p: &mut Painter<'_>, app: &App, walk: &Walk, page: &WelcomeLayout, since: f64) {
    let t = &p.tokens.tour;
    let (w, h) = app.tour.size;
    let (cx, cy) = page.places.mark;
    let whole = p.alpha;
    let thumbs = &walk.practice.app.clips.thumbs;
    let index = &walk.practice.app.clips.index.entries;
    let n = index.len().max(1) as f64;
    let drift = if app.reduced { 0.0 } else { app.sky * 0.02 };
    let size = (h * 0.15).max(p.tokens.layout.tab_bar * 1.6);
    for (i, entry) in index.iter().enumerate() {
        let picture = entry.thumbnail.as_ref().and_then(|k| thumbs.get(k));
        let Some(Some(picture)) = picture else {
            continue;
        };
        let turn = (i as f64 / n + drift) * std::f64::consts::TAU;
        let deep = 0.78 + 0.22 * (turn * 2.0 + i as f64).sin();
        let k = come(since, 0.25 + i as f64 * 0.09, t.word_beats, p.tokens);
        let out = if app.reduced { 1.0 } else { 0.86 + 0.14 * k };
        let at = (
            cx + w * 0.36 * turn.cos() * out,
            // Lower under the words than over the mark: none lies on them.
            cy + h * (0.06 + if turn.sin() > 0.0 { 0.37 } else { 0.3 } * turn.sin()) * out,
        );
        let r = Rect::centered(at.0, at.1, size * deep * 16.0 / 9.0, size * deep);
        p.alpha = whole * k * (0.35 + 0.5 * deep);
        let radius = p.tokens.shape.radius_sm;
        // Each lights as it comes.
        let flash = (k * (1.0 - k) * 4.0).clamp(0.0, 1.0);
        let mint = accent(p);
        glow(p, at, r.w * 0.8, mint, 0.16 + 0.7 * flash);
        p.picture(false, "last clip", r, 0.0, radius, picture, 1.0);
        p.outline("last clip edge", r, radius, Ink::Line, 1.0, 1.0);
    }
    p.alpha = whole;
    let written = come(since, 0.1, p.tokens.tiers.rare.max_beats, p.tokens);
    let mark = Mark::centred(p.tokens.tour.mark[0], (cx, cy));
    let halo = accent(p);
    glow(p, (cx, cy), mark.side * 1.6, halo, 0.4 * written);
    let ring = MarkLook {
        mark,
        written,
        size: 0.0,
        grow: 1.0,
        blur: 0.0,
        keep: 1.0,
        sheen: None,
        down: (0.0, h),
    };
    p.items.push(Item::Intro {
        id: "last mark",
        part: IntroPart::Mark(ring),
        opacity: whole,
    });
    let step = walk.step();
    let look = (t.words[0], Weight::Light, Ink::Primary);
    let at = page.title.center();
    words(
        p,
        "welcome title",
        step.words,
        look,
        at,
        true,
        since - 0.5,
        app.reduced,
    );
    let k = come(since, 1.0, t.word_beats, p.tokens);
    sentence(p, step.says, page.head, (true, 1), k);
}

/// Where the mark's glint is, in the last scene: the star's last place.
pub(super) fn last_place(places: &Places, tokens: &Tokens) -> (f64, f64) {
    Mark::centred(tokens.tour.mark[0], places.mark).glint
}
