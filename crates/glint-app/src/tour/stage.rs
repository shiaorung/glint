//! The welcome's stage: northern lights over water, with its words, its star and one
//! scene at a time on them. Where everything is, and the parts every scene shares. Pure
//! layout and drawing.

use glint_core::clock::Timestamp;
use glint_core::tokens::{EasingName, Theme, Tokens};
use glint_ui::aurora::{Aurora, Hues};
use glint_ui::icons::Icon;
use glint_ui::scene::{Ink, IntroPart, Item, Rect};
use glint_ui::strings;
use glint_ui::text::Weight;
use glint_ui::welcome::LightLook;

use super::note::Note;
use super::practice::KEPT;
use super::steps::Chapter;
use super::walk::Star;
use crate::advice::Question;
use crate::app::{App, FirstRun};
use crate::view::{Painter, Target};

/// Where the parts of the guide are, window px.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Places {
    /// The window's size.
    pub size: (f64, f64),
    /// The made-up game.
    pub game: Rect,
    /// The seconds kept from it, under it.
    pub strip: Rect,
    /// A friend's chat, at the window's side.
    pub chat: Rect,
    /// Glint's icon by the clock, on the game.
    pub tray: Rect,
    /// The middle of the last scene's mark.
    pub mark: (f64, f64),
    /// Where the star stands over a chapter's name.
    pub chapter: (f64, f64),
}

impl Places {
    /// They in a window `size` big.
    pub fn new(size: (f64, f64), tokens: &Tokens) -> Self {
        let (t, l, s) = (&tokens.tour, &tokens.layout, &tokens.space);
        let (w, h) = size;
        // The game and its seconds stand over the note, as wide as a window is.
        let (top, foot) = (l.tab_bar + s.sm, Note::wide(size, tokens).rect.y - s.lg);
        let [open_w, open_h] = l.window_open;
        let scale = ((foot - top) / open_h).min((w - 2.0 * s.xl) / open_w);
        let (stage_w, stage_h) = (open_w * scale, open_h * scale);
        let (x, y) = ((w - stage_w) / 2.0, top + (foot - top - stage_h) / 2.0);
        let cell = (stage_w - (KEPT - 1) as f64 * s.sm) / KEPT as f64;
        let strip_h = cell * 9.0 / 16.0;
        let game_h = stage_h - strip_h - s.lg;
        let game_w = game_h * 16.0 / 9.0;
        let game = Rect::new((w - game_w) / 2.0, y, game_w, game_h);
        let [chat_w, chat_h] = t.card;
        let tray = (2.8 * l.row, l.row);
        Self {
            size,
            game,
            strip: Rect::new(x, y + stage_h - strip_h, stage_w, strip_h),
            chat: Rect::new(w - s.xl - chat_w, (h - chat_h) / 2.0, chat_w, chat_h),
            tray: Rect::new(
                game.x + game_w - tray.0 - s.md,
                game.y + game_h - tray.1 - s.md,
                tray.0,
                tray.1,
            ),
            mark: (w / 2.0, h * 0.34),
            chapter: (w / 2.0, h * 0.4),
        }
    }

    /// Where the app shows: all of the window, or, `away` of the way to the clock, on
    /// its way there.
    pub fn shown(&self, away: f64) -> Rect {
        let mix = |a: f64, b: f64| a + (b - a) * away;
        let (t, (w, h)) = (self.tray, self.size);
        Rect::new(mix(0.0, t.x), mix(0.0, t.y), mix(w, t.w), mix(h, t.h))
    }

    /// Where the star stands to point at `r`, off its nearest corner to the window's
    /// middle, or on `at`, a place on it, where it is too big to stand beside.
    pub fn beside(&self, r: Rect, at: (f64, f64), tokens: &Tokens) -> (f64, f64) {
        let (w, h) = self.size;
        if r.w > w / 2.0 || r.h > h / 2.0 {
            return at;
        }
        let (x, y) = r.center();
        let off = tokens.tour.star * 0.3;
        (
            if x > w / 2.0 {
                r.x - off
            } else {
                r.x + r.w + off
            },
            if y > h / 2.0 {
                r.y - off
            } else {
                r.y + r.h + off
            },
        )
    }
}

/// Where a page of the welcome is.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct WelcomeLayout {
    /// Its words, lined up on their middle.
    pub title: Rect,
    /// Under them: what Glint does, or what this PC is made of.
    pub head: Rect,
    /// Its rows: what sets Glint apart, or the settings recommended.
    pub rows: Vec<Rect>,
    /// Each row's answers, where it has any.
    pub parts: Vec<Vec<(Target, Rect)>>,
    /// A question's answers, each on its card.
    pub cards: Vec<Rect>,
    /// The way past.
    pub skip: Option<Rect>,
    /// The way back.
    pub back: Option<Rect>,
    /// Turns the recommendations into controls.
    pub edit: Option<Rect>,
    /// The guide's parts.
    pub places: Places,
    /// Its note, where it goes to.
    pub note: Option<Note>,
    /// Its chapters.
    pub chapters: Vec<Rect>,
    /// The save keys take a press.
    pub press: bool,
    /// The app the guide is tried in takes the hand, all over the window.
    pub live: bool,
    /// The lights stand alone between two chapters: a press here, under the strip that
    /// moves the window, goes on.
    pub apart: Option<Rect>,
}

impl WelcomeLayout {
    /// What takes the pointer.
    pub fn regions(&self, asked: Question) -> Vec<(Rect, Target)> {
        let mut out = Vec::new();
        let (w, h) = self.places.size;
        let whole = Rect::new(0.0, 0.0, w, h);
        if let Some(under) = self.apart {
            return vec![(under, Target::Confirm)];
        }
        out.extend(self.live.then_some((whole, Target::Practice)));
        // Its glass takes a press and does nothing.
        out.extend(self.note.map(|n| (n.rect, Target::None)));
        out.extend(self.parts.iter().flatten().map(|(t, r)| (*r, *t)));
        let cards = self.cards.iter().enumerate();
        out.extend(cards.map(|(i, r)| (*r, Target::Answer(asked, i))));
        let chapters = Chapter::ALL.iter().zip(&self.chapters);
        out.extend(chapters.map(|(c, r)| (*r, Target::Chapter(*c))));
        let keys = self.note.filter(|_| self.press).map(|n| n.keys);
        out.extend(keys.map(|r| (r, Target::Press)));
        out.extend(self.skip.map(|r| (r, Target::Skip)));
        out.extend(self.back.map(|r| (r, Target::Back)));
        out.extend(self.edit.map(|r| (r, Target::Edit)));
        out
    }
}

/// The welcome's page laid out, its card or chief control, and its confirm button.
pub struct Page {
    /// The page.
    pub at: WelcomeLayout,
    /// The card, the keys, the folder or the switch.
    pub card: Rect,
    /// The button that goes on.
    pub confirm: Rect,
}

/// The page of the welcome shown in a window `size` big, or `None` when it is over.
pub fn layout(app: &App, size: (f64, f64), tokens: &Tokens) -> Option<Page> {
    let step = app.first_run?;
    let (t, l, s) = (&tokens.tour, &tokens.layout, &tokens.space);
    let (w, h) = size;
    let mut at = WelcomeLayout {
        places: Places::new(size, tokens),
        ..WelcomeLayout::default()
    };
    // The buttons, in a row about the window's middle.
    let steps = app.steps();
    let first = steps.first() == Some(&step) && app.tour.question == 0;
    let edit = step == FirstRun::Advice && !app.tour.changes.is_empty();
    let skips = !matches!(
        step,
        FirstRun::Folder | FirstRun::Startup | FirstRun::Hotkey
    );
    let skip_w = if step == FirstRun::Ask {
        l.skip_button
    } else {
        l.step_button
    };
    let n = 1 + usize::from(!first) + usize::from(edit);
    let row_w =
        n as f64 * (l.step_button + s.sm) - s.sm + f64::from(u8::from(skips)) * (skip_w + s.sm);
    let y = h - s.xl - l.row;
    let mut x = (w - row_w) / 2.0;
    let mut button = |w: f64| {
        let r = Rect::new(x, y, w, l.row);
        x += w + s.sm;
        r
    };
    at.back = (!first).then(|| button(l.step_button));
    at.skip = skips.then(|| button(skip_w));
    at.edit = edit.then(|| button(l.step_button));
    let mut confirm = button(l.step_button);
    let top = l.tab_bar;
    let foot = y - s.xl;
    let words = |i: usize| t.words[i] * tokens.type_.line;
    let says = t.says * tokens.type_.line;
    let wide = |y: f64, h: f64| Rect::new(s.xl, y, w - 2.0 * s.xl, h);
    let mut card = Rect::default();
    match step {
        FirstRun::Hello => {
            let block = 2.0 * words(0) + s.lg + says;
            let reel = reel(size, tokens);
            let room = reel.y - top;
            at.title = wide(top + (room - block) / 2.0, 2.0 * words(0));
            at.head = wide(at.title.y + at.title.h + s.lg, says);
            let water = reel.y + reel.h;
            let gap = s.xl;
            let row_w = ((w - 4.0 * gap) / 3.0).min(t.card[0] * 1.3);
            let x = (w - 3.0 * row_w - 2.0 * gap) / 2.0;
            let row_h = l.setting + s.sm;
            let y = water + (foot - water - row_h) * 0.62;
            at.rows = (0..3)
                .map(|i| Rect::new(x + f64::from(i) * (row_w + gap), y, row_w, row_h))
                .collect();
        }
        FirstRun::Ask => {
            let asked = app.tour.asked();
            let n = asked.words().len() as f64;
            let gap = s.lg;
            let card_w = ((w - 2.0 * s.xl - (n - 1.0) * gap) / n).min(t.card[0]);
            let card_h = card_w * t.card[1] / t.card[0];
            let ring = 2.0 * t.ring[0];
            let block = ring + s.xl + words(1) + s.xl + s.sm + card_h;
            let y = top + (foot - top - block) / 2.0;
            at.head = wide(y, ring);
            at.title = wide(y + ring + s.xl, words(1));
            let y = y + block - card_h;
            let x = (w - n * card_w - (n - 1.0) * gap) / 2.0;
            at.cards = (0..n as u32)
                .map(|i| Rect::new(x + f64::from(i) * (card_w + gap), y, card_w, card_h))
                .collect();
        }
        FirstRun::Advice => card = super::advised::layout(app, &mut at, (top, foot), w, tokens),
        FirstRun::Hotkey | FirstRun::Folder | FirstRun::Startup => {
            let control = 2.0 * t.panel[0] / 3.0;
            let block = words(1) + s.sm + says + s.xl * 2.0 + control;
            let y = top + (foot - top - block) / 2.0;
            at.title = wide(y, words(1));
            at.head = wide(y + at.title.h + s.sm, says);
            let y = y + block - control;
            let card_w = l.page.min(w - 2.0 * s.xl);
            card = match step {
                FirstRun::Folder => {
                    let h = l.setting + s.sm;
                    Rect::new((w - card_w) / 2.0, y + (control - h) / 2.0, card_w, h)
                }
                _ => Rect::new((w - card_w) / 2.0, y, card_w, control),
            };
        }
        FirstRun::Guide => {
            super::guide::layout(app, &mut at, &mut confirm, size, tokens);
        }
    }
    Some(Page { at, card, confirm })
}

/// The frames the opening lets by, over the water.
pub(super) fn reel(size: (f64, f64), tokens: &Tokens) -> Rect {
    let water = size.1 * tokens.tour.horizon;
    let h = (size.1 * 0.15).max(tokens.layout.tab_bar * 2.0);
    Rect::new(0.0, water - h - tokens.space.sm, size.0, h)
}

/// Where the star is on a page before the guide.
pub(crate) fn star_place(app: &App, size: (f64, f64), tokens: &Tokens) -> (f64, f64) {
    let Some(page) = layout(app, size, tokens) else {
        return (size.0 / 2.0, size.1 / 2.0);
    };
    let t = &tokens.tour;
    match app.first_run {
        Some(FirstRun::Hello) | None => {
            let r = reel(size, tokens);
            (size.0 * t.now, r.y + r.h / 2.0)
        }
        Some(FirstRun::Ask) => {
            let asked = app.tour.asked();
            let card = page.at.cards.get(app.tour.answers.chosen(asked));
            if let Some(card) = card.filter(|_| app.tour.answered()) {
                return (card.x + card.w - t.star * 0.2, card.y + t.star * 0.2);
            }
            ring_point(page.at.head, app.tour.question, tokens)
        }
        Some(FirstRun::Startup) => {
            let (x, y) = page.card.center();
            (x + tokens.layout.setting + t.star, y - t.star)
        }
        Some(_) => (page.card.x + page.card.w, page.card.y),
    }
}

/// The end of the ring the answers write, `n` of them given.
fn ring_point(head: Rect, n: usize, tokens: &Tokens) -> (f64, f64) {
    let (cx, cy) = head.center();
    let turn = n as f64 / Question::ALL.len() as f64 * std::f64::consts::TAU;
    let r = tokens.tour.ring[0];
    (cx + r * turn.sin(), cy - r * turn.cos())
}

/// Seconds since the step shown came.
pub(super) fn since_step(app: &App, now: Timestamp) -> f64 {
    now.saturating_since(app.step_at).as_secs_f64()
}

/// How far a part that comes `after` seconds into a scene is there, 0 to 1.
pub(super) fn come(since: f64, after: f64, beats: f64, tokens: &Tokens) -> f64 {
    let length = tokens.beats(beats).as_secs_f64().max(1e-6);
    let t = ((since - after) / length).clamp(0.0, 1.0);
    tokens.ease(EasingName::EaseOut).ease(t)
}

/// The lights: their colors for the scene shown, and how strong they are.
pub(crate) fn lights(app: &App, size: (f64, f64), now: Timestamp, tokens: &Tokens) -> Aurora {
    let t = &tokens.tour;
    let look = |place: f64| {
        let n = t.hues.len();
        let i = (place.max(0.0).floor() as usize) % n;
        let k = place.max(0.0).fract();
        Hues::of(t.hues[i]).toward(&Hues::of(t.hues[(i + 1) % n]), k)
    };
    let place = app.tour.scene.value(now);
    // A theme chosen in the guide lights the sky at once.
    let own = app.tour.themed.value(now).clamp(0.0, 1.0);
    let hues = look(place).toward(&worn(look(place), tokens), own);
    let [open, behind] = t.lights;
    let k = app.tour.dimmed.value(now).clamp(0.0, 1.0);
    let steps = tokens.sky.ambient_fps;
    Aurora {
        window: Rect::new(0.0, 0.0, size.0, size.1),
        // In the ambient clock's own steps, so what is behind the glass is drawn again
        // only when it moved.
        time: (app.sky * steps).floor() / steps,
        horizon: t.horizon,
        strength: open + (behind - open) * k,
        across: t.across * place,
        hues,
    }
}

/// `hues` in the light of the theme worn.
fn worn(hues: Hues, tokens: &Tokens) -> Hues {
    let accent = glint_ui::sky::rgb(tokens.accent(glint_core::tokens::Theme::Dark));
    let mix = |a: [f64; 3], b: [f64; 3], k: f64| [0, 1, 2].map(|i| a[i] + (b[i] - a[i]) * k);
    // An accent is pale, to be read on; as light it is full of its color.
    let full = |by: f64| accent.map(|c| c.powf(by));
    Hues {
        glow: mix(hues.void, full(2.6), 0.7),
        veil: full(1.9),
        crest: mix(accent, [1.0; 3], 0.35),
        ..hues
    }
}

/// `text` word by word, each rising into its place as it comes, about `x`: its middle
/// when `middle`, else its left. `since` is how long it has been there, seconds.
#[expect(clippy::too_many_arguments, reason = "a line's words, place and time")]
pub(super) fn words(
    p: &mut Painter<'_>,
    id: &'static str,
    text: &str,
    (size, weight, ink): (f64, Weight, Ink),
    (x, cy): (f64, f64),
    middle: bool,
    since: f64,
    reduced: bool,
) {
    let t = &p.tokens.tour;
    let step = p.tokens.beats(t.word_step_beats).as_secs_f64();
    let whole = p.text_width(text, size, weight);
    let left = if middle { x - whole / 2.0 } else { x };
    let mut from = 0;
    for (i, word) in text.split(' ').enumerate() {
        let after = if reduced { 0.0 } else { i as f64 * step };
        let k = come(since, after, t.word_beats, p.tokens);
        let at = left + p.text_width(&text[..from], size, weight);
        from += word.len() + 1;
        let rise = if reduced { 0.0 } else { (1.0 - k) * t.rise };
        if k > 0.0 {
            p.text(id, word, size, weight, at, cy + rise, ink, k);
        }
    }
}

/// A sentence under a page's words, fading in once they are there, as wide as `r` lets
/// it be: a second line where one is too short and `most` allows it.
pub(super) fn sentence(
    p: &mut Painter<'_>,
    text: &str,
    r: Rect,
    (middle, most): (bool, usize),
    k: f64,
) {
    let (size, line) = (p.tokens.tour.says, p.tokens.tour.says * p.tokens.type_.line);
    // On the lights it is stronger than on a panel.
    let (ink, k) = if middle {
        (Ink::Primary, k * 0.86)
    } else {
        (Ink::Secondary, k)
    };
    let broken = crate::tooltip::wrap(text, r.w, |t| p.text_width(t, size, Weight::Regular));
    for (i, words) in broken.iter().take(most).enumerate() {
        let width = p.text_width(words, size, Weight::Regular);
        let x = if middle {
            r.x + (r.w - width) / 2.0
        } else {
            r.x
        };
        let cy = r.y + (i as f64 + 0.5) * line;
        p.text("welcome line", words, size, Weight::Regular, x, cy, ink, k);
    }
}

/// A light laid on the stage, `radius` px round `at`.
pub(super) fn glow(
    p: &mut Painter<'_>,
    at: (f64, f64),
    radius: f64,
    color: [f64; 3],
    strength: f64,
) {
    let opacity = p.alpha;
    p.items.push(Item::Intro {
        id: "welcome light",
        part: IntroPart::Light(LightLook {
            at,
            radius,
            color,
            strength,
        }),
        opacity,
    });
}

/// The accent as light over the lights, which are the night's under every theme.
pub(super) fn accent(p: &Painter<'_>) -> [f64; 3] {
    glint_ui::welcome::srgb(p.tokens.accent(Theme::Dark))
}

/// The star that leads through the welcome, and the lights it leaves on its way.
pub(crate) fn star(p: &mut Painter<'_>, app: &App, now: Timestamp) {
    let t = &p.tokens.tour;
    let [light, trail] = t.star_light;
    let star: Star = app.tour.star;
    if star.is_nowhere() {
        return;
    }
    let crest = lights(app, app.tour.size, now, p.tokens).hues.crest;
    let step = p.tokens.beats(t.trail_beats).as_secs_f64();
    let flying = star.along(now, p.tokens) < 1.0;
    let since = now.saturating_since(app.tour.came).as_secs_f64();
    let came = come(since, 0.0, 1.0, p.tokens);
    if flying && !app.reduced {
        for i in (1..=t.trail).rev() {
            let back = std::time::Duration::from_secs_f64(i as f64 * step);
            let was = star.at_before(now, back, p.tokens);
            let k = 1.0 - i as f64 / (t.trail + 1) as f64;
            glow(
                p,
                was,
                t.star * (0.2 + 0.5 * k),
                crest,
                trail * k * k * came,
            );
        }
    }
    let at = star.at(now, p.tokens);
    // It breathes with the lights.
    let breath = 0.5 + 0.5 * (app.sky * 1.7).sin();
    glow(
        p,
        at,
        t.star_glow,
        crest,
        light * (0.8 + 0.2 * breath) * came,
    );
    let side = t.star * (0.94 + 0.06 * breath);
    // Light on the lights, over a light window too as they come and go.
    let theme = std::mem::replace(&mut p.theme, Theme::Dark);
    p.glint_mark("welcome star", at, side, Ink::Primary, came);
    p.theme = theme;
}

/// A ring of light that calls the hand to `r`: it swells and goes, over and over.
pub(super) fn call(p: &mut Painter<'_>, app: &App, r: Rect, since: f64) {
    let t = &p.tokens.tour;
    let every = p.tokens.beats(t.call_beats).as_secs_f64().max(1e-6);
    let radius = p.tokens.shape.radius_sm.min(r.h / 2.0);
    let k = if app.reduced {
        0.4
    } else {
        (since / every).fract()
    };
    let grow = p.tokens.space.md * p.tokens.ease(EasingName::EaseOut).ease(k);
    let out = Rect::new(r.x - grow, r.y - grow, r.w + 2.0 * grow, r.h + 2.0 * grow);
    let width = p.tokens.layout.focus;
    p.outline("call", r, radius, Ink::Glacier, 0.55, width / 2.0);
    let fade = (1.0 - k) * (k * 8.0).min(1.0);
    p.outline("call ring", out, radius + grow, Ink::Glacier, fade, width);
}

/// One of the welcome's buttons: the one that goes on is lit.
pub(super) fn button(
    p: &mut Painter<'_>,
    word: &str,
    r: Rect,
    (hover, on, chief): (bool, bool, bool),
) {
    let tokens = p.tokens;
    let radius = r.h / 2.0;
    if chief {
        p.fill("confirm", r, radius, Ink::Accent, 1.0);
        let size = tokens.type_.body;
        let width = p.text_width(word, size, Weight::SemiBold);
        let (cx, cy) = r.center();
        p.text(
            "confirm word",
            word,
            size,
            Weight::SemiBold,
            cx - width / 2.0,
            cy,
            Ink::OnAccent,
            1.0,
        );
        return;
    }
    p.glass_item("step button", r, radius, glint_ui::scene::Surface::Card);
    if on {
        p.fill("step button on", r, radius, Ink::Accent, tokens.look.chosen);
    } else if hover {
        p.fill("step button hover", r, radius, Ink::Fill, 1.0);
    }
    p.centered_sized("step button word", word, r, tokens.type_.body, Ink::Primary);
}

/// Keys as they are drawn on a keyboard, about `middle`, `height` px high.
pub(super) fn caps(
    p: &mut Painter<'_>,
    keys: &str,
    middle: (f64, f64),
    height: f64,
    (live, down, ink): (bool, f64, Ink),
) {
    let gap = p.tokens.space.sm * height / p.tokens.layout.setting;
    let size = height * 0.34;
    let parts: Vec<&str> = keys.split('+').map(str::trim).collect();
    let wide = |p: &mut Painter<'_>, part: &str| {
        (p.text_width(part, size, Weight::Medium) + height * 0.66).max(height)
    };
    let widths: Vec<f64> = parts.iter().map(|part| wide(p, part)).collect();
    let whole = widths.iter().sum::<f64>() + gap * (parts.len().max(1) - 1) as f64;
    let mut x = middle.0 - whole / 2.0;
    let radius = height * 0.24;
    // A key goes down a little as it is pressed.
    let travel = height * 0.07;
    for (part, w) in parts.iter().zip(widths) {
        let base = Rect::new(x, middle.1 - height / 2.0 + travel, w, height);
        let top = Rect::new(x, middle.1 - height / 2.0 + travel * down, w, height);
        p.fill("key foot", base, radius, Ink::Background, 0.9);
        p.fill("key foot", base, radius, Ink::Fill, 0.6);
        p.fill("key", top, radius, Ink::Background, 1.0);
        p.fill("key", top, radius, Ink::Fill, 1.6_f64.min(1.0));
        let (edge, strength) = if live {
            (Ink::Accent, 0.9)
        } else {
            (Ink::Line, 1.0)
        };
        p.outline(
            "key edge",
            top,
            radius,
            edge,
            strength,
            p.tokens.layout.hairline,
        );
        let width = p.text_width(part, size, Weight::Medium);
        let (cx, cy) = top.center();
        p.text(
            "hotkey",
            part,
            size,
            Weight::Medium,
            cx - width / 2.0,
            cy,
            ink,
            1.0,
        );
        x += w + gap;
    }
}

/// Draws the page `step`.
pub(crate) fn draw(
    p: &mut Painter<'_>,
    app: &App,
    page: &WelcomeLayout,
    (card, confirm): (Rect, Rect),
    step: FirstRun,
    now: Timestamp,
) {
    let since = since_step(app, now);
    let whole = p.alpha;
    match step {
        FirstRun::Hello => hello(p, app, page, since),
        FirstRun::Ask => super::ask::draw(p, app, page, since, now),
        FirstRun::Advice => super::advised::draw(p, app, page, card, since, now),
        FirstRun::Hotkey | FirstRun::Folder | FirstRun::Startup => {
            sets_up(p, app, page, card, step, since, now);
        }
        FirstRun::Guide => super::guide::draw(p, app, page, now),
    }
    p.alpha = whole * come(since, 0.0, p.tokens.tour.word_beats, p.tokens);
    let (dx, dy) = (p.dx, p.dy);
    if step == FirstRun::Guide {
        super::guide::carry(p, app, now);
    }
    let hover = |t: Target| app.hover == t;
    if let Some(r) = page.back {
        button(p, strings::BACK, r, (hover(Target::Back), false, false));
    }
    if let Some(r) = page.skip {
        let hover = hover(Target::Skip);
        match step {
            FirstRun::Guide => super::guide::skip(p, r, hover),
            FirstRun::Ask => button(p, strings::SKIP_QUESTIONS, r, (hover, false, false)),
            _ => button(p, strings::SKIP, r, (hover, false, false)),
        }
    }
    if let Some(r) = page.edit {
        let on = app.tour.editing;
        button(p, strings::EDIT, r, (hover(Target::Edit), on, false));
    }
    let last = app.steps().last() == Some(&step);
    let word = match step {
        FirstRun::Hello => strings::BEGIN,
        FirstRun::Advice if !app.tour.changes.is_empty() => strings::PROCEED,
        FirstRun::Guide if !app.tour.at_end() => strings::NEXT,
        _ if last => strings::DONE,
        _ => strings::NEXT,
    };
    if !crate::able::can(app, Target::Confirm) {
        p.alpha *= p.tokens.look.disabled;
    }
    button(p, word, confirm, (hover(Target::Confirm), false, true));
    (p.dx, p.dy, p.alpha) = (dx, dy, whole);
}

/// What sets Glint apart: a glyph, its name and what it says.
const APART: [(Icon, &str, &str); 3] = [
    (
        Icon::Gamepad,
        strings::HELLO_OUTSIDE,
        strings::HELLO_OUTSIDE_SAYS,
    ),
    (Icon::Folder, strings::HELLO_HERE, strings::HELLO_HERE_SAYS),
    (Icon::Razor, strings::HELLO_KEPT, strings::HELLO_KEPT_SAYS),
];

/// The opening: what Glint is for, over the moments of a game going by.
fn hello(p: &mut Painter<'_>, app: &App, page: &WelcomeLayout, since: f64) {
    let t = &p.tokens.tour;
    moments(p, app, since);
    let line = page.title.h / 2.0;
    let x = page.title.center().0;
    let second = p.tokens.beats(2.4 * t.word_beats).as_secs_f64();
    let look = (t.words[0], Weight::Light, Ink::Primary);
    let title = page.title.y;
    let lines = [
        (strings::HELLO_FIRST, title + line / 2.0, 0.0),
        (strings::HELLO_THEN, title + line * 1.5, second),
    ];
    for (text, cy, after) in lines {
        let at = (x, cy);
        words(
            p,
            "welcome title",
            text,
            look,
            at,
            true,
            since - after,
            app.reduced,
        );
    }
    let after = 2.0 * second;
    let k = come(since, after, t.word_beats, p.tokens);
    sentence(p, strings::HELLO_WHAT, page.head, (true, 1), k);
    let step = p.tokens.beats(t.word_step_beats).as_secs_f64();
    for (i, ((icon, name, says), r)) in APART.iter().zip(&page.rows).enumerate() {
        let k = come(since, after + (i + 2) as f64 * step, t.word_beats, p.tokens);
        let whole = p.alpha;
        p.alpha = whole * k;
        super::advised::told(p, *icon, name, says, *r);
        p.alpha = whole;
    }
}

/// The game's moments, from the star at now to the left and gone, over the water and in
/// it.
fn moments(p: &mut Painter<'_>, app: &App, since: f64) {
    let reel = reel(app.tour.size, p.tokens);
    let pictures = &app.tour.reel;
    if pictures.is_empty() {
        return;
    }
    let w = reel.h * 16.0 / 9.0;
    let cell = w + p.tokens.space.lg;
    let now = app.tour.size.0 * p.tokens.tour.now;
    // How many have come so far, and the part of the next that has.
    let come_out = app.sky / super::practice::APART / 2.6;
    let radius = p.tokens.shape.radius_sm;
    let come = come(since, 0.0, 1.5, p.tokens);
    let whole = p.alpha;
    let shown = (now / cell).ceil() as i64 + 1;
    for n in (come_out.floor() as i64 - shown)..=(come_out.floor() as i64) {
        let age = come_out - n as f64;
        let x = now - age * cell;
        let far = ((now - x) / now).clamp(0.0, 1.0);
        let k = come * (1.0 - far * far) * age.min(1.0);
        if k <= 0.0 || x + w < 0.0 {
            continue;
        }
        let picture = &pictures[n.rem_euclid(pictures.len() as i64) as usize];
        let r = Rect::new(x, reel.y, w, reel.h);
        p.alpha = whole * k;
        p.picture(false, "moment", r, 0.0, radius, picture, 1.0);
        p.outline(
            "moment edge",
            r,
            radius,
            Ink::Line,
            1.0,
            p.tokens.layout.hairline,
        );
        // Its light in the water, upside down.
        let water = Rect::new(
            x,
            reel.y + reel.h + 2.0 * p.tokens.space.sm,
            w,
            reel.h * 0.7,
        );
        p.uv = [0.0, 1.0, 1.0, 0.3];
        p.picture(false, "moment in water", water, 0.0, radius, picture, 0.13);
        p.uv = glint_ui::scene::WHOLE;
    }
    p.alpha = whole;
}

/// The steps that set Glint up: the save keys, the clips folder, starting with Windows.
fn sets_up(
    p: &mut Painter<'_>,
    app: &App,
    page: &WelcomeLayout,
    card: Rect,
    step: FirstRun,
    since: f64,
    now: Timestamp,
) {
    let t = &p.tokens.tour;
    let (title, says) = match step {
        FirstRun::Hotkey => (strings::KEYS_WORDS, strings::HOTKEY_OFFER),
        FirstRun::Folder => (strings::FOLDER_WORDS, strings::FOLDER_SAYS),
        _ => (strings::STARTUP, strings::STARTUP_OFFER),
    };
    let look = (t.words[1], Weight::Light, Ink::Primary);
    let at = page.title.center();
    words(
        p,
        "welcome title",
        title,
        look,
        at,
        true,
        since,
        app.reduced,
    );
    let k = come(since, 0.3, t.word_beats, p.tokens);
    sentence(p, says, page.head, (true, 1), k);
    let whole = p.alpha;
    p.alpha = whole * come(since, 0.15, t.word_beats, p.tokens);
    match step {
        FirstRun::Hotkey => {
            let taken = app.save_keys_taken();
            let ink = if taken { Ink::Secondary } else { Ink::Primary };
            let height = card.h;
            caps(p, &app.hotkey, card.center(), height, (!taken, 0.0, ink));
            if taken {
                crate::system_view::taken_mark(p, card);
            }
        }
        FirstRun::Folder => {
            p.glass_item("folder", card, card.h / 2.0, glint_ui::scene::Surface::Card);
            let pad = p.tokens.space.lg;
            let r = Rect::new(card.x + pad, card.y, card.w - 2.0 * pad, card.h);
            if app.hover == Target::Folder {
                p.fill("folder hover", card, card.h / 2.0, Ink::Fill, 1.0);
            }
            crate::view::folder_row(p, app, r);
        }
        _ => {
            let on = app.system.startup == Some(true);
            let thumb = crate::widgets::Thumb::of(app, Target::Startup, on, now);
            let can = crate::able::can(app, Target::Startup);
            let strength = if can { 1.0 } else { p.tokens.look.disabled };
            let hover = app.hover == Target::Startup;
            let mark = p.mark();
            crate::widgets::switch(p, startup_switch(card, p.tokens), thumb, hover, strength);
            p.scale_since(mark, card.center(), p.tokens.tour.switch);
        }
    }
    p.alpha = whole;
}

/// Where that switch's row is, so that its switch is in the middle of `card`.
fn startup_switch(card: Rect, tokens: &Tokens) -> Rect {
    let row = tokens.layout.row;
    let (x, y) = card.center();
    Rect::centered(x, y, 1.5 * row, row)
}
