//! The System tab: the settings pages listed
//! down the left, and the page chosen beside them under its name. A page is cards
//! of rows that belong together, each card as tall as its rows: a setting's name on
//! the left, its control on the right, a hairline between rows. The cards scroll
//! under the page's name when they do not fit, so the tab works at any size. Laid
//! out and drawn here, pure.

use std::collections::HashMap;

use glint_core::clock::Timestamp;
use glint_core::config::{
    Appearance, Arrangement, CaptureMode, Config, IslandOpens, Overlay as OverlaySettings, Panel,
    Runs, TrackRole,
};
use glint_core::ipc::HotkeyAction;
use glint_core::media::RateControl;
use glint_core::mixer::Strip;
use glint_core::profiles::Output;
use glint_core::tokens::Tokens;
use glint_ui::icons::Icon;
use glint_ui::scene::{Clip, Ink, Rect, Surface};
use glint_ui::strings;
use glint_ui::text::Weight;

use crate::able::Reads;
use crate::about::About;
use crate::app::{App, Knob, OVERLAY_EVENTS, shows, sides};
use crate::field::Field;
use crate::presence::{Open, Slot};
use crate::system::{
    AFTER_LENGTH, DISPLAY_LIST, Dial, GAME_LISTS, HOTKEYS, Page, combo, games, memory_text,
    track_on,
};
use crate::view::{Painter, Target};
use crate::widgets::{self, Segment};

/// One readout on the Performance page.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Cost {
    /// The encoder in use: its backend, codec, size, rate and bitrate.
    Encoder,
    /// Taking (composing) a frame, per frame.
    Picture,
    /// Handing it to the encoder, per frame.
    Encode,
    /// The encoder engine's load.
    Load,
    /// Frames dropped since capture began.
    Dropped,
    /// An audio track's busy share, by its place in the status.
    Track(usize),
    /// The service's share of the processors.
    Processor,
    /// The service's memory.
    Memory,
}

/// A setting's row: its glyph and name on the left; its control is placed apart.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Row {
    /// The whole row.
    pub rect: Rect,
    /// Its glyph, before the name.
    pub icon: Option<Icon>,
    /// It is a game's: the game's own icon is its glyph.
    pub game: bool,
    /// Its name (a track's or a program's, or a setting's from `strings`).
    pub name: String,
    /// How its name reads: disabled with its control, or inactive where
    /// its setting does not apply now (an off track, a sound not recorded, the
    /// Island's way of opening with no Island, a readout of what is not running).
    pub reads: Reads,
}

/// A setting that shows something else than its default: a dot at
/// its row's left, which a press (or Enter) turns back to the default.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Mark {
    /// The dot's middle.
    pub dot: (f64, f64),
    /// Where a press takes it: the row's left margin, a setting's height.
    pub rect: Rect,
    /// The row's controls, in order.
    pub targets: Vec<Target>,
}

/// An audio track's slider.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct TrackRow {
    /// 0 the game, 1 the mic, then each app.
    pub index: usize,
    /// Its gain slider's track.
    pub dial: Rect,
}

/// The overlay page's controls.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct OverlayLayout {
    /// On or off.
    pub on: Rect,
    /// The mini HUD.
    pub hud: Rect,
    /// The keycap of the keys that make it take clicks, held.
    pub interact: Rect,
    /// The canvas: the game's last frame with the overlay on it, its parts named;
    /// its quadrants pick the corner.
    pub preview: Rect,
    /// The play button at the canvas's middle: the overlay plays its sample live,
    /// on the display it goes on.
    pub play: Rect,
    /// Each slider's track.
    pub knobs: Vec<(Knob, Rect)>,
    /// Where each slider's value is written.
    pub values: Vec<(Knob, Rect)>,
}

/// Where everything on the System tab is, scrolled.
#[derive(Clone, Debug, Default)]
pub struct SystemLayout {
    /// The list of pages, on the sky: as tall as its entries.
    pub sidebar: Rect,
    /// Each page's entry in it.
    pub pages: Vec<(Page, Rect)>,
    /// The page's column: its name, then its cards.
    pub panel: Rect,
    /// The page's name.
    pub title: Rect,
    /// The search's chip, at the head of the list, level with the page's name.
    pub search: Rect,
    /// What of the page shows: cards scroll under its edges.
    pub view: Rect,
    /// Each card's glass, scrolled.
    pub cards: Vec<Rect>,
    /// The hairlines between a card's rows.
    pub lines: Vec<Rect>,
    /// The rows' full height, unscrolled.
    pub content: f64,
    /// The page's rows, top to bottom.
    pub rows: Vec<Row>,
    /// The settings changed from their defaults.
    pub marks: Vec<Mark>,
    /// Switches: what each sets, its place (the track at the place's right).
    pub switches: Vec<(Target, Rect)>,
    /// Fields, picked or typed.
    pub fields: Vec<(Field, Rect)>,
    /// Segmented controls, each its parts.
    pub segments: Vec<Vec<(Target, Rect)>>,
    /// Sliders' tracks.
    pub sliders: Vec<(Dial, Rect)>,
    /// Where a slider's value is written, right-aligned.
    pub values: Vec<(Dial, Rect)>,
    /// Glyph buttons: what each does, where, its glyph.
    pub buttons: Vec<(Target, Rect, Icon)>,
    /// Each hotkey's keycap, by its index in [`HOTKEYS`].
    pub binds: Vec<(usize, Rect)>,
    /// The save lengths ([`Target::Length`]).
    pub lengths: Vec<(usize, Rect)>,
    /// The room clips take: each its bytes, the share of the most one bar shows, and
    /// its row's control column.
    pub spaces: Vec<(u64, f64, Rect)>,
    /// The audio tracks' sliders.
    pub tracks: Vec<TrackRow>,
    /// The clips folder.
    pub folder: Option<Rect>,
    /// The webhook's glyph: lit while an address is stored.
    pub webhook: Option<(f64, f64)>,
    /// The overlay page.
    pub overlay: OverlayLayout,
    /// Readouts, each where its value is written.
    pub costs: Vec<(Cost, Rect)>,
    /// Every control in keyboard order, the page's entry first.
    pub order: Vec<(Rect, Target)>,
    /// Places the pointer reaches that the keyboard does not (a field's chevron).
    pub extra: Vec<(Rect, Target)>,
    /// Names whose sentence a rest on them shows.
    pub abouts: Vec<(Rect, About)>,
}

impl SystemLayout {
    /// How far the page can scroll.
    pub fn max_scroll(&self) -> f64 {
        (self.content - self.view.h).max(0.0)
    }

    /// Where `x` falls along `dial`'s track, 0 to 1.
    pub fn dial_value(&self, dial: Dial, x: f64) -> f32 {
        let track = self
            .sliders
            .iter()
            .find(|(d, _)| *d == dial)
            .map(|(_, r)| *r);
        track.map_or(0.0, |r| along(r, x))
    }

    /// Where `x` falls along an overlay slider, 0 to 1.
    pub fn knob_value(&self, knob: Knob, x: f64) -> f32 {
        let track = self
            .overlay
            .knobs
            .iter()
            .find(|(k, _)| *k == knob)
            .map(|(_, r)| *r);
        track.map_or(0.0, |r| along(r, x))
    }

    /// A field's place.
    pub fn field(&self, field: Field) -> Option<Rect> {
        self.fields
            .iter()
            .find(|(f, _)| *f == field)
            .map(|(_, r)| *r)
    }

    /// What the keyboard's ring goes round for `target`, laid out at `r`: the
    /// control as it is drawn, and its corners. A switch's pill rather
    /// than its row's height; a field whole, its chevron with it; a changed
    /// setting's mark round its glyph; the overlay's canvas at its own corners.
    pub(crate) fn ringed(&self, target: Target, r: Rect, tokens: &Tokens) -> (Rect, f64) {
        let small = tokens.shape.radius_sm;
        if self.switches.iter().any(|(t, _)| *t == target) {
            let pill = widgets::switch_track(r, tokens);
            return (pill, pill.h / 2.0);
        }
        match target {
            Target::Field(f) => (self.field(f).unwrap_or(r), small),
            // Round its glyph, inside the margin with a gap each side, as the glyph
            // is: the ring never touches the name or the card's edge.
            Target::Reset(i) => self.marks.get(i).map_or((r, small), |m| {
                let xs = tokens.space.xs;
                let ring = (reset_glyph(m, tokens) + 2.0 * xs).min(m.rect.w - xs);
                let d = (ring - 2.0 * xs).max(0.0);
                (Rect::centered(m.dot.0, m.dot.1, d, d), d / 2.0)
            }),
            Target::Corner(_) => (r, tokens.shape.radius_lg),
            Target::PlayOverlay => (r, r.h / 2.0),
            _ => (r, small),
        }
    }
}

/// A changed setting's mark's glyph at full size: as large as the margin allows
/// with a gap each side, so it never touches the name or the card's edge.
fn reset_glyph(mark: &Mark, tokens: &Tokens) -> f64 {
    (mark.rect.w - tokens.space.xs).min(tokens.layout.icon)
}

fn along(r: Rect, x: f64) -> f32 {
    ((x - r.x) / r.w.max(1.0)).clamp(0.0, 1.0) as f32
}

/// Rows going down the page in cards, and the column their controls sit in.
#[derive(Clone, Copy)]
struct Grid {
    /// The cards' left and width.
    card_x: f64,
    card_w: f64,
    /// The top of the card open now, and how many rows it holds.
    card: Option<(f64, usize)>,
    /// The rows' left and width.
    x: f64,
    w: f64,
    /// The control column's left and width.
    cx: f64,
    cw: f64,
    /// The next row's top.
    y: f64,
    /// A control's height.
    row: f64,
    /// A setting's row height.
    setting: f64,
    /// The gap between squares in a row.
    gap: f64,
    /// A card's inset above its first row and below its last, and the gap after it.
    inset: f64,
    after: f64,
    /// A hairline's width.
    hairline: f64,
}

impl Grid {
    /// Starts a card, closing the one open.
    fn card(&mut self, l: &mut SystemLayout) {
        self.close(l);
        self.card = Some((self.y, 0));
        self.y += self.inset;
    }

    /// Closes the card open, if any.
    fn close(&mut self, l: &mut SystemLayout) {
        if let Some((top, _)) = self.card.take() {
            self.y += self.inset;
            l.cards
                .push(Rect::new(self.card_x, top, self.card_w, self.y - top));
            self.y += self.after;
        }
    }

    /// The next row, `h` tall, under a hairline when its card has rows above it.
    fn row(
        &mut self,
        l: &mut SystemLayout,
        icon: Option<Icon>,
        name: impl Into<String>,
        h: f64,
        reads: Reads,
    ) -> Rect {
        if let Some((_, rows)) = &mut self.card {
            if *rows > 0 {
                l.lines
                    .push(Rect::new(self.x, self.y, self.w, self.hairline));
            }
            *rows += 1;
        }
        let r = Rect::new(self.x, self.y, self.w, h);
        l.rows.push(Row {
            rect: r,
            icon,
            game: false,
            name: name.into(),
            reads,
        });
        self.y += h;
        r
    }

    /// The row of the game shown as `name`.
    fn game(&mut self, l: &mut SystemLayout, name: &str) -> Rect {
        let r = self.setting(l, None, name, Reads::Live);
        if let Some(row) = l.rows.last_mut() {
            row.game = true;
        }
        r
    }

    /// A setting's row.
    fn setting(
        &mut self,
        l: &mut SystemLayout,
        icon: Option<Icon>,
        name: &str,
        reads: Reads,
    ) -> Rect {
        let h = self.setting;
        self.row(l, icon, name, h, reads)
    }

    /// The control column in row `r`: a control's height, level with a setting's
    /// row at its top.
    fn control(&self, r: Rect) -> Rect {
        let h = r.h.min(self.setting);
        Rect::new(self.cx, r.y + (h - self.row) / 2.0, self.cw, self.row)
    }

    /// A square at the control column's right end in row `r`, `back` squares in.
    fn about(&self, l: &mut SystemLayout, r: Rect, about: About) {
        let w = (self.cx - self.gap - r.x).max(0.0);
        l.abouts
            .push((Rect::new(r.x, r.y, w, r.h.min(self.setting)), about));
    }

    fn square(&self, r: Rect, back: usize) -> Rect {
        let c = self.control(r);
        let x = c.x + c.w - self.row - back as f64 * (self.row + self.gap);
        Rect::new(x, c.y, self.row, self.row)
    }
}

/// The System tab of `app` in `content`.
pub fn layout(app: &App, content: Rect, tokens: &Tokens) -> SystemLayout {
    let (t, s, ty) = (&tokens.layout, &tokens.space, &tokens.type_);
    let mut l = SystemLayout::default();
    // The list, and the page beside it as wide as it may be, centered together.
    let h = (content.h - s.lg).max(0.0);
    let room = (content.w - 3.0 * s.xl - t.sidebar).max(0.0);
    let pw = room.min(t.page);
    let group = t.sidebar + s.xl + pw;
    let left = content.x + ((content.w - group) / 2.0).max(s.lg);
    // The page's name sits over its cards; the list starts level with the cards.
    let title_h = ty.heading * ty.line + s.md;
    let top = content.y + title_h;
    // The list sits on the sky, its first entry's top level with the first card's.
    let n = Page::ALL.len() as f64;
    let list_h = n * t.row + (n - 1.0) * s.xs;
    l.sidebar = Rect::new(left, top, t.sidebar, list_h.min((h - title_h).max(0.0)));
    for (i, page) in Page::ALL.into_iter().enumerate() {
        let y = l.sidebar.y + i as f64 * (t.row + s.xs);
        l.pages
            .push((page, Rect::new(l.sidebar.x, y, l.sidebar.w, t.row)));
    }
    l.panel = Rect::new(left + t.sidebar + s.xl, content.y, pw, h);
    // Its name lines up with its cards' edge, as a game's name does over its clips.
    l.title = Rect::new(l.panel.x, content.y, pw, title_h - s.md);
    // Where a settings window's search sits: at its list's head.
    let mid = l.title.y + l.title.h / 2.0;
    l.search = Rect::new(l.sidebar.x, mid - t.row / 2.0, t.row, t.row);
    l.extra.push((l.search, Target::Search));
    l.view = Rect::new(l.panel.x, top, l.panel.w, (h - title_h).max(0.0));
    // The overlay's canvas stays at the page's head, at the shape of what it shows,
    // as wide as the cards unless that would take more than its share of the
    // height; the settings scroll under it, so one and what it does are in view
    // together at any size.
    if app.system.page == Page::Overlay {
        let (fw, fh) = preview_shape(app);
        let ph = (pw * fh / fw).min(l.view.h * t.preview_share).max(0.0);
        let w = ph * fw / fh;
        l.overlay.preview = Rect::new(l.panel.x + (pw - w) / 2.0, top, w, ph);
        // Its play button sits at its middle, where a still's play button does and
        // the overlay, in a corner, never is: the hit size, round.
        let (cx, cy) = l.overlay.preview.center();
        l.overlay.play = Rect::centered(cx, cy, t.hit, t.hit);
        let below = ph + s.md;
        l.view = Rect::new(l.panel.x, top + below, pw, (l.view.h - below).max(0.0));
    }
    // Laid out once to learn its height, then again scrolled as far as it may be.
    let mut dry = l.clone();
    page(app, &mut dry, tokens, 0.0);
    let scroll = app.system.scroll.clamp(0.0, dry.max_scroll());
    let current = app.system.page;
    if let Some((_, r)) = l.pages.iter().find(|(p, _)| *p == current) {
        l.order.push((*r, Target::Page(current)));
    }
    page(app, &mut l, tokens, scroll);
    marks(app, &mut l, tokens);
    l
}

/// Each row whose controls show something else than with the defaults gets a
/// mark in its left margin, which the keyboard reaches just before the row's
/// first control.
fn marks(app: &App, l: &mut SystemLayout, tokens: &Tokens) {
    let (t, s) = (&tokens.layout, &tokens.space);
    let defaults = (Config::default(), OverlaySettings::default());
    let mut first = Vec::new();
    for row in &l.rows {
        let r = row.rect;
        let inside: Vec<(usize, Target)> = l
            .order
            .iter()
            .enumerate()
            .filter(|(_, (c, t))| {
                let cy = c.y + c.h / 2.0;
                !matches!(t, Target::Page(_)) && cy >= r.y && cy < r.y + r.h
            })
            .map(|(i, (_, t))| (i, *t))
            .collect();
        if !inside.iter().any(|(_, t)| changed(app, &defaults, *t)) {
            continue;
        }
        let h = r.h.min(t.setting);
        let margin = r.x - l.panel.x;
        let rect = Rect::new(l.panel.x, r.y, margin, h);
        let (x, _) = rect.center();
        first.push((inside[0].0, l.marks.len()));
        l.marks.push(Mark {
            dot: (x.min(r.x - s.sm), r.y + h / 2.0),
            rect,
            targets: inside.into_iter().map(|(_, t)| t).collect(),
        });
    }
    // Into the keyboard's order, each before its row's first control.
    for (at, i) in first.into_iter().rev() {
        let rect = l.marks[i].rect;
        l.order.insert(at, (rect, Target::Reset(i)));
    }
}

/// The page's rows and controls, `scroll` px down.
fn page(app: &App, l: &mut SystemLayout, tokens: &Tokens, scroll: f64) {
    let (t, s) = (&tokens.layout, &tokens.space);
    // A card's rows keep `space.xl` from its sides: the left one holds a changed
    // setting's mark clear of both the rim and the name.
    let x = l.panel.x + s.xl;
    let w = (l.panel.w - 2.0 * s.xl).max(0.0);
    let cw = t.control.min(w * 0.55);
    let mut g = Grid {
        card_x: l.panel.x,
        card_w: l.panel.w,
        card: None,
        x,
        w,
        cx: x + w - cw,
        cw,
        y: l.view.y - scroll,
        row: t.row,
        setting: t.setting,
        gap: s.sm,
        inset: s.xs,
        after: s.md,
        hairline: t.hairline,
    };
    let start = g.y;
    let c = &app.config;
    match app.system.page {
        Page::General => {
            g.card(l);
            let known = app.system.startup.is_some();
            let r = g.setting(
                l,
                None,
                strings::STARTUP,
                Reads::unless(known, Reads::Disabled),
            );
            switch(l, &g, r, Target::Startup, tokens);
            let r = g.setting(l, None, strings::UPDATES, Reads::Live);
            if app.system.release.is_some() && c.system.update_check {
                let ctl = g.control(r);
                let b = Rect::new(
                    ctl.x + ctl.w - t.switch[0] - s.md - t.row,
                    ctl.y,
                    t.row,
                    t.row,
                );
                button(l, b, Target::Release, Icon::Export);
            }
            switch(l, &g, r, Target::UpdateCheck, tokens);
            let r = g.setting(l, None, strings::REVIEW, Reads::Live);
            g.about(l, r, About::Review);
            switch(l, &g, r, Target::Review, tokens);
            // The app's own manners in one card; what it tells the world in the next.
            let r = g.setting(l, None, strings::SOUNDS, Reads::Live);
            slider(l, &g, r, Dial::Volume, false, tokens);
            g.card(l);
            let r = g.setting(l, None, strings::WEBHOOK, Reads::Live);
            g.about(l, r, About::Webhook);
            // Its glyph, lit while an address is stored, leads its buttons.
            let lit = g.square(r, if app.webhook { 2 } else { 1 });
            l.webhook = Some(lit.center());
            if app.webhook {
                button(l, g.square(r, 1), Target::ClearWebhook, Icon::Trash);
            }
            button(l, g.square(r, 0), Target::PasteWebhook, Icon::Paste);
            let r = g.setting(l, None, strings::LOGS, Reads::Live);
            button(l, g.square(r, 0), Target::Logs, Icon::Logs);
            let r = g.setting(l, None, strings::GUIDE, Reads::Live);
            button(l, g.square(r, 0), Target::Guide, Icon::Play);
        }
        Page::Video => {
            // The picture recorded, its size, rate and color, in one card; then
            // what is captured.
            g.card(l);
            let r = g.setting(l, None, strings::RESOLUTION, Reads::Live);
            field(l, &g, r, Field::Height);
            let r = g.setting(l, None, strings::DOWNSCALE_FILTER, Reads::Live);
            g.about(l, r, About::Filter);
            field(l, &g, r, Field::Filter);
            let r = g.setting(l, None, strings::FRAME_RATE, Reads::Live);
            field(l, &g, r, Field::Fps);
            let r = g.setting(l, None, strings::COLOR_SPACE, Reads::Live);
            g.about(l, r, About::ColorSpace);
            field(l, &g, r, Field::ColorSpace);
            let r = g.setting(l, None, strings::COLOR_RANGE, Reads::Live);
            g.about(l, r, About::ColorRange);
            field(l, &g, r, Field::ColorRange);
            g.card(l);
            let r = g.setting(l, None, strings::CAPTURE, Reads::Live);
            g.about(l, r, About::Capture);
            let modes = [CaptureMode::Window, CaptureMode::Monitor].map(Target::Mode);
            segments(l, &g, r, &modes);
            let r = g.setting(l, None, strings::CURSOR, Reads::Live);
            switch(l, &g, r, Target::Cursor, tokens);
            let r = g.setting(l, None, strings::DESKTOP_CAPTURE, Reads::Live);
            g.about(l, r, About::Desktop);
            switch(l, &g, r, Target::Desktop, tokens);
        }
        Page::Encoder => {
            // The stream: what is encoded and at what rate. Each rate control shows
            // only what it reads.
            // QVBR and look-ahead wait for the encoder to read ahead (PRE_ANALYSIS):
            // until then a config holding them shows, and runs, VBR without.
            let e = &c.encode;
            g.card(l);
            let r = g.setting(l, None, strings::ENCODER, Reads::Live);
            g.about(l, r, About::Encoder);
            field(l, &g, r, Field::Encoder);
            let r = g.setting(l, None, strings::CODEC, Reads::Live);
            g.about(l, r, About::Codec);
            field(l, &g, r, Field::Codec);
            let r = g.setting(l, None, strings::RATE_CONTROL, Reads::Live);
            g.about(l, r, About::RateControl);
            let mut rates = vec![RateControl::Cbr, RateControl::Vbr, RateControl::Cqp];
            if glint_core::config::PRE_ANALYSIS {
                rates.push(RateControl::Qvbr);
            }
            let rates: Vec<Target> = rates.into_iter().map(Target::Rate).collect();
            segments(l, &g, r, &rates);
            let rows: &[(&str, Field)] = match e.rate() {
                RateControl::Cbr => &[(strings::BITRATE, Field::Bitrate)],
                RateControl::Vbr => &[
                    (strings::BITRATE, Field::Bitrate),
                    (strings::MAX_BITRATE, Field::MaxBitrate),
                ],
                RateControl::Cqp => &[(strings::QP, Field::Qp)],
                RateControl::Qvbr => &[
                    (strings::QUALITY_LEVEL, Field::Quality),
                    (strings::BITRATE, Field::Bitrate),
                    (strings::MAX_BITRATE, Field::MaxBitrate),
                ],
            };
            for (name, f) in rows {
                let r = g.setting(l, None, name, Reads::Live);
                if let Some(about) = About::of(Target::Field(*f)) {
                    g.about(l, r, about);
                }
                field(l, &g, r, *f);
            }
            let r = g.setting(l, None, strings::KEYFRAME, Reads::Live);
            g.about(l, r, About::Keyframe);
            field(l, &g, r, Field::Keyframe);
            // How the encoder works: its effort and its tools, where they apply.
            g.card(l);
            let r = g.setting(l, None, strings::PRESET, Reads::Live);
            g.about(l, r, About::Preset);
            field(l, &g, r, Field::Preset);
            if e.codec == glint_core::media::Codec::H264 {
                let r = g.setting(l, None, strings::PROFILE, Reads::Live);
                g.about(l, r, About::Profile);
                field(l, &g, r, Field::Profile);
            }
            if glint_core::config::PRE_ANALYSIS
                && matches!(e.rate(), RateControl::Vbr | RateControl::Qvbr)
            {
                let r = g.setting(l, None, strings::LOOK_AHEAD, Reads::Live);
                g.about(l, r, About::LookAhead);
                switch(l, &g, r, Target::Lookahead, tokens);
            }
            if e.rate() != RateControl::Cqp {
                let r = g.setting(l, None, strings::PSYCHO_VISUAL, Reads::Live);
                g.about(l, r, About::PsychoVisual);
                switch(l, &g, r, Target::PsychoVisual, tokens);
            }
        }
        Page::Audio => {
            // The tracks recorded under the rate they are encoded at.
            g.card(l);
            let r = g.setting(l, None, strings::BITRATE, Reads::Live);
            g.about(l, r, About::AudioBitrate);
            field(l, &g, r, Field::AudioBitrate);
            for i in 0..2 + c.audio.apps.len() {
                let on = track_on(c, i).unwrap_or(false);
                let (icon, name) = track_name(app, i);
                let r = g.row(
                    l,
                    Some(icon),
                    name,
                    t.setting,
                    Reads::unless(on, Reads::Inactive),
                );
                let ctl = g.control(r);
                // Every slider ends at the same place, a switch or a button after it.
                let right = t.switch[0].max(t.row);
                let dial = Rect::new(
                    ctl.x + t.handle,
                    ctl.y,
                    (ctl.w - right - s.md - 2.0 * t.handle).max(1.0),
                    t.row,
                );
                l.sliders.push((Dial::Gain(i), dial));
                l.order
                    .push((reach(dial, t.handle), Target::Dial(Dial::Gain(i), 0.0)));
                if i < 2 {
                    switch(l, &g, r, Target::TrackOn(i), tokens);
                } else {
                    button(l, g.square(r, 0), Target::DropApp(i), Icon::Close);
                }
                l.tracks.push(TrackRow { index: i, dial });
                // The mic's device, under its track.
                if i == 1 {
                    let reads = Reads::unless(on, Reads::Inactive);
                    let r = g.setting(l, None, strings::INPUT, reads);
                    field(l, &g, r, Field::Input);
                }
            }
            // The apps with sound open now, faint, each a plus away from a track
            // of its own; then a program found by browsing.
            g.card(l);
            for (i, a) in app.addable_sounds().iter().enumerate() {
                let r = g.row(
                    l,
                    Some(Icon::App),
                    a.name.clone(),
                    t.setting,
                    Reads::Inactive,
                );
                button(l, g.square(r, 0), Target::AddSound(i), Icon::Plus);
            }
            // Browsing sits in the glyph column, under the apps' glyphs.
            let r = g.row(l, None, String::new(), t.setting, Reads::Live);
            let add = Rect::centered(r.x + t.icon / 2.0, r.y + r.h / 2.0, t.row, t.row);
            button(l, add, Target::AddApp, Icon::Folder);
        }
        Page::Hotkeys => {
            let len_w = t.row * 1.6;
            let names = [
                strings::SAVE,
                strings::SAVE,
                strings::SCREENSHOT,
                strings::MARKER,
                strings::RETARGET,
                strings::SCENE,
                strings::SCENE,
            ];
            for (i, (action, icon)) in HOTKEYS.iter().enumerate() {
                // What capture does, saving, marking and retargeting, in one card;
                // then Studio's scenes.
                if matches!(action, HotkeyAction::Save | HotkeyAction::NextScene) {
                    g.card(l);
                }
                let r = g.setting(l, Some(*icon), names[i], Reads::Live);
                if let Some(about) = About::of(Target::Bind(i)) {
                    g.about(l, r, about);
                }
                let ctl = g.control(r);
                // Every keycap ends at the card's right; a save's length leads its key.
                let cap_w = (ctl.w - len_w - s.sm).max(t.row);
                let cap = Rect::new(ctl.x + ctl.w - cap_w, ctl.y, cap_w, t.row);
                if i < 2 {
                    let len = Rect::new(cap.x - s.sm - len_w, ctl.y, len_w, t.row);
                    l.lengths.push((i, len));
                    l.order.push((len, Target::Length(i)));
                }
                l.binds.push((i, cap));
                l.order.push((cap, Target::Bind(i)));
            }
            // What a press of the save keys does besides.
            let length = |l: &mut SystemLayout, end: f64, r: Rect, i: usize| {
                let len = Rect::new(end - len_w, r.y, len_w, t.row);
                l.lengths.push((i, len));
                l.order.push((len, Target::Length(i)));
            };
            g.card(l);
            let r = g.setting(l, None, strings::AFTER, Reads::Live);
            g.about(l, r, About::After);
            let ctl = g.control(r);
            length(l, ctl.x + ctl.w - t.switch[0] - s.md, ctl, AFTER_LENGTH);
            switch(l, &g, r, Target::After, tokens);
            let r = g.setting(l, None, strings::COPY, Reads::Live);
            g.about(l, r, About::CopySaved);
            switch(l, &g, r, Target::CopySaved, tokens);
            let r = g.setting(l, None, strings::PER_GAME, Reads::Live);
            g.about(l, r, About::PerGame);
            switch(l, &g, r, Target::PerGame, tokens);
            if c.save.per_game {
                for (k, game) in app.known_games().iter().enumerate() {
                    let r = g.game(l, app.games.name(&game.name, &game.exe));
                    let ctl = g.control(r);
                    length(l, ctl.x + ctl.w, ctl, AFTER_LENGTH + 1 + k);
                }
            }
        }
        Page::Overlay => overlay_page(app, l, &mut g, tokens),
        Page::Storage => {
            // Where clips go and how long they stay; then the buffer.
            g.card(l);
            let r = g.setting(l, None, strings::FOLDER, Reads::Live);
            let folder = g.control(r);
            l.folder = Some(folder);
            l.order.push((folder, Target::Folder));
            // The clean-up, then its two limits, which wait while it is off.
            let r = g.setting(l, None, strings::CLEAN_UP, Reads::Live);
            g.about(l, r, About::CleanUp);
            switch(l, &g, r, Target::CleanUp, tokens);
            let off = Reads::unless(app.config.storage.clean, Reads::Disabled);
            let r = g.setting(l, None, strings::AGE, off);
            g.about(l, r, About::CleanAge);
            field(l, &g, r, Field::Clean);
            let r = g.setting(l, None, strings::SIZE, off);
            g.about(l, r, About::CleanSize);
            field(l, &g, r, Field::CleanSize);
            g.card(l);
            let r = g.setting(l, None, strings::BUFFER, Reads::Live);
            g.about(l, r, About::Buffer);
            slider(l, &g, r, Dial::Buffer, true, tokens);
            let r = g.setting(l, None, strings::MEMORY, Reads::Live);
            g.about(l, r, About::Memory);
            slider(l, &g, r, Dial::Memory, true, tokens);
            let r = g.setting(l, None, strings::KEEP, Reads::Live);
            g.about(l, r, About::Keep);
            slider(l, &g, r, Dial::Keep, true, tokens);
            spaces(app, l, &mut g);
        }
        Page::Games => {
            for (list, icon) in GAME_LISTS.iter().enumerate() {
                let name = if list == 0 {
                    strings::RECORD
                } else {
                    strings::IGNORE
                };
                g.card(l);
                let r = g.setting(l, Some(*icon), name, Reads::Live);
                button(l, g.square(r, 0), Target::AddGame(list), Icon::Plus);
                for (k, exe) in games(c, list).iter().enumerate() {
                    let r = g.row(l, None, exe.clone(), t.setting, Reads::Live);
                    button(l, g.square(r, 0), Target::DropGame(list, k), Icon::Close);
                }
            }
            g.card(l);
            let r = g.setting(l, Some(Icon::Display), strings::BY_DISPLAY, Reads::Live);
            g.about(l, r, About::Display);
            button(l, g.square(r, 0), Target::AddGame(DISPLAY_LIST), Icon::Plus);
            let by_display = app.profiles.as_ref().map_or(&[][..], |p| &p.display[..]);
            for (k, exe) in by_display.iter().enumerate() {
                let r = g.row(l, None, exe.clone(), t.setting, Reads::Live);
                button(
                    l,
                    g.square(r, 0),
                    Target::DropGame(DISPLAY_LIST, k),
                    Icon::Close,
                );
            }
        }
        Page::Window => {
            g.card(l);
            let r = g.setting(l, None, strings::THEME, Reads::Live);
            field(l, &g, r, Field::Theme);
            let r = g.setting(l, None, strings::MODE, Reads::Live);
            segments(l, &g, r, &Appearance::ALL.map(Target::Appearance));
            let r = g.setting(l, None, strings::FONT, Reads::Live);
            field(l, &g, r, Field::Font);
            g.card(l);
            let r = g.setting(l, None, strings::LAYOUT, Reads::Live);
            g.about(l, r, About::Layout);
            let arrangements = Arrangement::ALL.map(Target::Arrange);
            segments(l, &g, r, &arrangements);
            // How the Island opens: dim where there is no Island.
            let island = app.config.window.arrangement == Arrangement::Island;
            let r = g.setting(
                l,
                None,
                strings::ISLAND,
                Reads::unless(island, Reads::Inactive),
            );
            let ways = IslandOpens::ALL.map(Target::IslandOpens);
            segments(l, &g, r, &ways);
            let r = g.setting(l, None, strings::SOURCES, Reads::Live);
            switch(l, &g, r, Target::Shown(Panel::Sources), tokens);
            // When Studio's meters run.
            let r = g.setting(l, None, strings::METERS, Reads::Live);
            g.about(l, r, About::Meters);
            segments(l, &g, r, &Runs::ALL.map(Target::Meters));
            // And its canvas's preview: with focus only, it frosts over.
            let r = g.setting(l, None, strings::CANVAS, Reads::Live);
            g.about(l, r, About::Canvas);
            segments(l, &g, r, &Runs::ALL.map(Target::CanvasRuns));
            // The open clip's picture.
            let r = g.setting(l, None, strings::ROUNDED, Reads::Live);
            g.about(l, r, About::Rounded);
            switch(l, &g, r, Target::Rounded, tokens);
        }
        Page::Performance => performance_page(app, l, &mut g),
    }
    g.close(l);
    l.content = g.y - start;
}

/// The readouts in their cards, in order: capture's, the encoder at work
/// and what each frame costs it; then the service's share of the machine.
const READOUTS: [&[Cost]; 2] = [
    &[
        Cost::Encoder,
        Cost::Picture,
        Cost::Encode,
        Cost::Load,
        Cost::Dropped,
    ],
    &[Cost::Processor, Cost::Memory],
];

/// The readouts: rows in cards, as the settings are, a name at the left
/// and its reading at the right, then a card of each audio track's share. A row
/// whose measure is not running now is faint, as a setting that cannot act is.
/// The service's share of the machine opens with its priority, the one setting
/// here.
/// The room the clips and exports take, then each game's, the most first.
fn spaces(app: &App, l: &mut SystemLayout, g: &mut Grid) {
    let mut games: HashMap<&str, u64> = HashMap::new();
    for entry in &app.clips.index.entries {
        *games
            .entry(crate::clips_view::game_name(app, entry))
            .or_default() += entry.bytes;
    }
    let mut games: Vec<(&str, u64)> = games.into_iter().filter(|(_, b)| *b > 0).collect();
    games.sort_by_key(|(name, bytes)| (std::cmp::Reverse(*bytes), *name));
    let Some(most) = games.first().map(|(_, bytes)| *bytes as f64) else {
        return;
    };
    g.card(l);
    let r = g.setting(l, None, strings::USED, Reads::Live);
    let total = games.iter().map(|(_, bytes)| bytes).sum();
    l.spaces.push((total, 0.0, g.control(r)));
    for (name, bytes) in games {
        let r = g.game(l, name);
        l.spaces.push((bytes, bytes as f64 / most, g.control(r)));
    }
}

fn performance_page(app: &App, l: &mut SystemLayout, g: &mut Grid) {
    for (i, card) in READOUTS.iter().enumerate() {
        g.card(l);
        if i + 1 == READOUTS.len() {
            let r = g.setting(l, None, strings::PRIORITY, Reads::Live);
            g.about(l, r, About::Priority);
            field(l, g, r, Field::Priority);
        }
        for &cost in *card {
            let dim = reads_of(&measured(app, cost));
            let r = g.setting(l, None, cost_label(cost), dim);
            let about = match cost {
                Cost::Picture => Some(About::Render),
                Cost::Encode => Some(About::Encode),
                Cost::Load => Some(About::Load),
                Cost::Dropped => Some(About::Dropped),
                _ => None,
            };
            if let Some(about) = about {
                g.about(l, r, about);
            }
            // The encoder's line is long: it takes all but the name's third.
            let ctl = g.control(r);
            let at = if cost == Cost::Encoder {
                Rect::new(g.x + g.w / 3.0, ctl.y, g.w * 2.0 / 3.0, ctl.h)
            } else {
                ctl
            };
            l.costs.push((cost, at));
        }
    }
    let status = app.status.as_ref();
    let tracks = status.map(|s| s.audio.as_slice()).unwrap_or_default();
    if !tracks.is_empty() {
        g.card(l);
    }
    for (i, track) in tracks.iter().enumerate() {
        let icon = match track.role {
            TrackRole::Game => Icon::Gamepad,
            TrackRole::Mic => Icon::Mic,
            TrackRole::App => Icon::App,
            TrackRole::Mix => Icon::Mixer,
        };
        let dim = reads_of(&measured(app, Cost::Track(i)));
        let r = g.row(l, Some(icon), track.name.clone(), g.setting, dim);
        l.costs.push((Cost::Track(i), g.control(r)));
    }
}

/// What a readout shows: a measurement, a real zero among them, or
/// which of three reasons there is none, each drawn its own way.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Reading {
    /// A measurement: its figure and its unit.
    Value(String, Option<&'static str>),
    /// It is measured and has no sample yet: capture has only just begun.
    Waiting,
    /// Nothing measures it here: the service is not there, or the encoder's load,
    /// read only while the HUD shows, is not being read.
    Unavailable,
    /// What it measures is not running: nothing is captured, or the track is off.
    Inactive,
}

/// How a readout's row reads: inactive while what it measures is not running.
fn reads_of(reading: &Reading) -> Reads {
    Reads::unless(*reading != Reading::Inactive, Reads::Inactive)
}

/// What readout `cost` shows with `app`'s status. With the service gone nothing is
/// measured: its last figures are not now's.
pub(crate) fn measured(app: &App, cost: Cost) -> Reading {
    let Some(status) = app.status.as_ref().filter(|_| app.connected) else {
        return Reading::Unavailable;
    };
    let perf = &status.perf;
    let capturing = status.target.is_some();
    // Capture's own: nothing to read until a game is captured, then nothing until
    // its first frames are timed.
    let framed = |read: &dyn Fn() -> Reading| match (capturing, perf.picture_us > 0) {
        (false, _) => Reading::Inactive,
        (true, false) => Reading::Waiting,
        (true, true) => read(),
    };
    let ms = |us: u32| format!("{:.2}", f64::from(us) / 1000.0);
    let tenths = |permille: u16| format!("{:.1}", f64::from(permille) / 10.0);
    match cost {
        Cost::Encoder => match (&status.encoder, capturing) {
            (Some(e), _) => Reading::Value(encoder_line(e), None),
            (None, true) => Reading::Waiting,
            (None, false) => Reading::Inactive,
        },
        Cost::Picture => {
            framed(&|| Reading::Value(ms(perf.picture_us), Some(strings::MILLISECONDS)))
        }
        Cost::Encode => framed(&|| Reading::Value(ms(perf.encode_us), Some(strings::MILLISECONDS))),
        Cost::Load => framed(&|| {
            perf.encoder_percent.map_or(Reading::Unavailable, |n| {
                Reading::Value(n.to_string(), Some(strings::PERCENT))
            })
        }),
        // None dropped is a reading, once frames are being timed.
        Cost::Dropped => framed(&|| Reading::Value(perf.dropped.to_string(), None)),
        Cost::Track(i) => match status.audio.get(i) {
            Some(t) if t.live => Reading::Value(tenths(t.busy_permille), Some(strings::PERCENT)),
            Some(_) => Reading::Inactive,
            None => Reading::Unavailable,
        },
        // The service's share of the machine is read whenever the machine says.
        Cost::Processor if perf.memory_mb > 0 => {
            Reading::Value(tenths(perf.cpu_permille), Some(strings::PERCENT))
        }
        Cost::Memory if perf.memory_mb > 0 => {
            Reading::Value(perf.memory_mb.to_string(), Some(strings::MEGABYTES))
        }
        Cost::Processor | Cost::Memory => Reading::Unavailable,
    }
}

/// The encoder at work, in one line: its backend, codec, size, rate and bitrate.
fn encoder_line(e: &glint_core::ipc::EncoderStatus) -> String {
    let codec = crate::field::CODECS
        .iter()
        .position(|c| *c == e.codec)
        .map_or(String::new(), |i| Field::Codec.text(i as f64));
    let dot = strings::DOT;
    format!(
        "{}  {dot}  {codec}  {dot}  {} {} {}  {dot}  {} {}  {dot}  {} {}",
        e.backend,
        e.width,
        strings::TIMES,
        e.height,
        e.fps,
        strings::FPS_UNIT,
        e.bitrate_kbps,
        strings::KBPS
    )
}

/// A track's glyph and name: the game's, the mic's device or each app's program.
pub fn track_name(app: &App, i: usize) -> (Icon, String) {
    let status = app.status.as_ref();
    match i {
        0 => (
            Icon::Gamepad,
            status
                .and_then(|s| s.target.as_ref())
                .map(|t| t.name.clone())
                .filter(|n| !n.is_empty())
                .unwrap_or_else(|| strings::SOURCE_GAME.to_owned()),
        ),
        1 => (
            Icon::Mic,
            status
                .and_then(|s| s.audio.iter().find(|t| t.role == TrackRole::Mic))
                .map(|t| t.name.clone())
                .filter(|n| !n.is_empty())
                .unwrap_or_else(|| strings::MIC.to_owned()),
        ),
        i => (
            Icon::App,
            app.config
                .audio
                .apps
                .get(i - 2)
                .map(|a| app_name(app, a.exe.trim()))
                .unwrap_or_default(),
        ),
    }
}

/// A listed app by its product name, as the service last named it with sound open
/// or a window; else its executable without `.exe`.
fn app_name(app: &App, exe: &str) -> String {
    let studio = &app.studio;
    studio
        .sounding
        .iter()
        .chain(&studio.windows)
        .find(|a| a.exe.eq_ignore_ascii_case(exe))
        .map(|a| a.name.clone())
        .filter(|n| !n.is_empty())
        .unwrap_or_else(|| {
            let stem = exe
                .len()
                .checked_sub(4)
                .filter(|&n| exe.is_char_boundary(n) && exe[n..].eq_ignore_ascii_case(".exe"));
            stem.map_or(exe, |n| &exe[..n]).to_owned()
        })
}

/// The canvas's shape: the display the overlay goes on, else the
/// game's.
fn preview_shape(app: &App) -> (f64, f64) {
    overlay_display(app)
        .filter(|d| d.width > 0 && d.height > 0)
        .map(|d| (f64::from(d.width), f64::from(d.height)))
        .or_else(|| {
            overlay_backdrop(app).map(|p| (f64::from(p.width.max(1)), f64::from(p.height.max(1))))
        })
        .unwrap_or((16.0, 9.0))
}

/// Whether `target` stays where it is as the page scrolls: the list of pages,
/// its search and the overlay's canvas at the page's head,
/// with its play button.
pub(crate) fn pinned(target: Target) -> bool {
    matches!(
        target,
        Target::Page(_) | Target::Search | Target::Corner(_) | Target::PlayOverlay
    )
}

/// The overlay page under its canvas (laid out with the page's view, its
/// quadrants pick the corner): on, the HUD, the orbit and Convergence, the interact
/// keys, the three sliders and the events. Off, the rest stays in view, faded, and cannot act.
fn overlay_page(app: &App, l: &mut SystemLayout, g: &mut Grid, tokens: &Tokens) {
    let (t, s) = (&tokens.layout, &tokens.space);
    let o = &app.overlay;
    let off = Reads::unless(o.enabled, Reads::Disabled);
    l.order.push((l.overlay.preview, Target::Corner(o.corner)));
    // The canvas, then its button: over the quadrants, it takes the pointer there.
    l.order.push((l.overlay.play, Target::PlayOverlay));
    g.card(l);
    let r = g.setting(l, None, strings::SHOW, Reads::Live);
    l.overlay.on = switch(l, g, r, Target::OverlayOn, tokens);
    let r = g.setting(l, None, strings::HUD, off);
    g.about(l, r, About::Hud);
    l.overlay.hud = switch(l, g, r, Target::Hud, tokens);
    // How a save shows: the orbit always converges, so Convergence is
    // shown on and cannot be turned off while it is on.
    let r = g.setting(l, None, strings::ORBIT, off);
    g.about(l, r, About::Orbit);
    switch(l, g, r, Target::Orbit, tokens);
    let r = g.setting(
        l,
        None,
        strings::CONVERGENCE,
        Reads::unless(o.enabled && !o.orbit, Reads::Disabled),
    );
    g.about(l, r, About::Convergence);
    switch(l, g, r, Target::Convergence, tokens);
    // A keycap, set by pressing the keys, as the hotkeys are.
    let r = g.setting(l, None, strings::INTERACT, off);
    g.about(l, r, About::Interact);
    let ctl = g.control(r);
    l.overlay.interact = Rect::new(ctl.x, ctl.y, ctl.w, t.row);
    l.order.push((l.overlay.interact, Target::InteractKeys));
    g.card(l);
    for knob in Knob::ALL {
        let name = match knob {
            Knob::Size => strings::SIZE,
            Knob::Seconds => strings::DURATION,
            Knob::Opacity => strings::OPACITY,
        };
        let r = g.setting(l, None, name, off);
        let ctl = g.control(r);
        // Each writes its value: the preview shows a size and a strength, but not
        // how much of either.
        let value_w = t.row * 1.6;
        let track = Rect::new(
            ctl.x + t.handle,
            ctl.y,
            (ctl.w - value_w - s.sm - 2.0 * t.handle).max(1.0),
            t.row,
        );
        l.overlay.values.push((
            knob,
            Rect::new(ctl.x + ctl.w - value_w, ctl.y, value_w, t.row),
        ));
        l.overlay.knobs.push((knob, track));
        l.order
            .push((reach(track, t.handle), Target::Knob(knob, 0.0)));
    }
    // The events: a named row each, with its glyph and its switch, in a card of
    // their own.
    g.card(l);
    for (i, name) in OVERLAY_EVENTS.iter().enumerate() {
        let r = g.setting(l, Some(event_icon(name)), event_name(name), off);
        switch(l, g, r, Target::Event(i), tokens);
    }
}

/// An overlay event's name on its row.
fn event_name(name: &str) -> &'static str {
    match name {
        "pressed" => strings::EVENT_PRESSED,
        "saved" => strings::EVENT_SAVED,
        "failed" => strings::EVENT_FAILED,
        "screenshot" => strings::SCREENSHOT,
        "armed" => strings::EVENT_ARMED,
        "retarget" => strings::EVENT_RETARGET,
        "wrong_target" => strings::EVENT_WRONG_TARGET,
        "display" => strings::EVENT_DISPLAY,
        "ready" => strings::EVENT_READY,
        "reset" => strings::EVENT_RESET,
        "mic" => strings::EVENT_MIC,
        "webcam" => strings::EVENT_WEBCAM,
        "silent" => strings::EVENT_SILENT,
        "low_disk" => strings::EVENT_LOW_DISK,
        "dropped" => strings::EVENT_DROPPED,
        _ => strings::EVENT_STALLED,
    }
}

/// A slider's track widened by a handle each side, as the knob overhangs it.
fn reach(track: Rect, handle: f64) -> Rect {
    Rect::new(track.x - handle, track.y, track.w + 2.0 * handle, track.h)
}

/// A switch at the control column's right in row `r`. One that cannot act is
/// still in the order: the keys pass it by and a press on it is refused.
fn switch(l: &mut SystemLayout, g: &Grid, r: Rect, target: Target, tokens: &Tokens) -> Rect {
    let ctl = g.control(r);
    let w = tokens.layout.switch[0];
    let place = Rect::new(ctl.x + ctl.w - w, ctl.y, w, ctl.h);
    l.switches.push((target, place));
    l.order.push((place, target));
    place
}

/// A field filling the control column; a typed one's chevron opens its presets.
fn field(l: &mut SystemLayout, g: &Grid, r: Rect, field: Field) {
    let ctl = g.control(r);
    l.fields.push((field, ctl));
    if field.typed() {
        let body = Rect::new(ctl.x, ctl.y, (ctl.w - g.row).max(0.0), ctl.h);
        l.order.push((body, Target::Field(field)));
        let chevron = Rect::new(ctl.x + ctl.w - g.row, ctl.y, g.row, ctl.h);
        l.extra.push((chevron, Target::Open(field)));
    } else {
        l.order.push((ctl, Target::Field(field)));
    }
}

/// A segmented control filling the control column, a part per target.
fn segments(l: &mut SystemLayout, g: &Grid, r: Rect, targets: &[Target]) {
    let ctl = g.control(r);
    let part = ctl.w / targets.len().max(1) as f64;
    let parts: Vec<(Target, Rect)> = targets
        .iter()
        .enumerate()
        .map(|(i, target)| {
            (
                *target,
                Rect::new(ctl.x + i as f64 * part, ctl.y, part, ctl.h),
            )
        })
        .collect();
    l.order.extend(parts.iter().map(|(t, r)| (*r, *t)));
    l.segments.push(parts);
}

/// A slider across the control column, its value written at the right if `value`.
fn slider(l: &mut SystemLayout, g: &Grid, r: Rect, dial: Dial, value: bool, tokens: &Tokens) {
    let (t, s) = (&tokens.layout, &tokens.space);
    let ctl = g.control(r);
    let value_w = t.row * 2.0;
    let room = if value { value_w + s.sm } else { 0.0 };
    let track = Rect::new(
        ctl.x + t.handle,
        ctl.y,
        (ctl.w - room - 2.0 * t.handle).max(1.0),
        t.row,
    );
    l.sliders.push((dial, track));
    if value {
        l.values.push((
            dial,
            Rect::new(ctl.x + ctl.w - value_w, ctl.y, value_w, t.row),
        ));
    }
    l.order
        .push((reach(track, t.handle), Target::Dial(dial, 0.0)));
}

fn button(l: &mut SystemLayout, r: Rect, target: Target, icon: Icon) {
    l.buttons.push((target, r, icon));
    l.order.push((r, target));
}

/// Whether a switch's setting is on.
pub(crate) fn switched(app: &App, target: Target) -> bool {
    match target {
        Target::Startup => app.system.startup.unwrap_or(false),
        _ => switched_with(&app.config, &app.overlay, target).unwrap_or(false),
    }
}

/// Whether a switch's setting is on with `c` and `overlay`; `None` for what is
/// not a switch kept there (the startup switch is Windows's), or a track `c`
/// does not have.
pub(crate) fn switched_with(c: &Config, overlay: &OverlaySettings, target: Target) -> Option<bool> {
    Some(match target {
        Target::UpdateCheck => c.system.update_check,
        Target::Review => c.system.review,
        Target::CleanUp => c.storage.clean,
        Target::After => c.save.after,
        Target::PerGame => c.save.per_game,
        Target::CopySaved => c.save.copy,
        Target::Cursor => c.capture.cursor,
        Target::Desktop => c.capture.desktop,
        Target::Rounded => c.window.rounded,
        Target::Lookahead => c.encode.lookahead,
        Target::PsychoVisual => c.encode.psycho_visual,
        Target::OverlayOn => overlay.enabled,
        Target::Hud => overlay.hud,
        Target::Orbit => overlay.orbit,
        Target::Convergence => overlay.convergence || overlay.orbit,
        Target::Event(i) => shows(overlay, OVERLAY_EVENTS.get(i)?),
        Target::Shown(panel) => c.window.shows(panel),
        Target::TrackOn(i) => track_on(c, i)?,
        _ => return None,
    })
}

/// A keycap (the hotkeys', the overlay's interact keys'): the keys as text on a
/// key's fill, outlined in the accent while they are being set; faint where they
/// do not work (`ok` false).
fn keycap(p: &mut Painter<'_>, cap: Rect, text: &str, live: bool, ok: bool, hover: bool) {
    let tokens = p.tokens;
    let (t, s) = (&tokens.layout, &tokens.space);
    let radius = tokens.shape.radius_sm;
    p.ground("keycap", cap, radius, hover);
    if live {
        p.outline("keycap live", cap, radius, Ink::Accent, 1.0, t.focus);
    }
    let ink = if ok { Ink::Primary } else { Ink::Secondary };
    p.text_within(
        "hotkey",
        text,
        tokens.type_.body,
        Weight::Medium,
        cap.x + s.md,
        cap.y + cap.h / 2.0,
        (cap.w - s.md - t.row).max(0.0),
        ink,
        1.0,
    );
}

/// The mark at the end of a keycap whose keys another program holds.
pub(crate) fn taken_mark(p: &mut Painter<'_>, cap: Rect) {
    p.icon(
        "hotkey taken",
        Icon::Failed,
        (
            cap.x + cap.w - p.tokens.layout.row / 2.0,
            cap.y + cap.h / 2.0,
        ),
        Ink::Secondary,
        1.0,
    );
}

/// What control `target` shows with `c` and `overlay`, as a number to compare
/// with what it shows with the defaults; `None` where there is no
/// default to compare with: the startup switch (Windows keeps it), a gain or a
/// track the defaults do not have, a game's own profile, and what is not a
/// setting.
pub(crate) fn reading(c: &Config, overlay: &OverlaySettings, target: Target) -> Option<f64> {
    use crate::field::Home;
    let on = |b: bool| f64::from(u8::from(b));
    match target {
        Target::Field(f) | Target::Open(f) => matches!(
            f.home(),
            Home::Encode | Home::Audio | Home::Storage | Home::System | Home::Look
        )
        .then(|| f.get(c, &Output::default(), &Strip::default())),
        Target::Dial(Dial::Gain(i), _) => crate::system::gain(c, i).map(f64::from),
        Target::Dial(dial, _) => Some(dial.fraction(c)),
        Target::Knob(knob, _) => Some(f64::from(knob.fraction(overlay))),
        t => switched_with(c, overlay, t)
            .or_else(|| segment_with(c, t).map(|(_, chosen)| chosen))
            .map(on),
    }
}

/// Whether `target` shows something else than it would with the defaults.
pub(crate) fn changed(app: &App, defaults: &(Config, OverlaySettings), target: Target) -> bool {
    match (
        reading(&app.config, &app.overlay, target),
        reading(&defaults.0, &defaults.1, target),
    ) {
        (Some(now), Some(default)) => (now - default).abs() > 1e-6,
        _ => false,
    }
}

/// A segment's word, and whether it is the one chosen.
pub(crate) fn segment(app: &App, target: Target) -> (&'static str, bool) {
    segment_with(&app.config, target).unwrap_or(("", false))
}

/// A `Runs` choice's word.
fn runs_word(runs: Runs) -> &'static str {
    match runs {
        Runs::Focused => strings::FOCUSED,
        Runs::Always => strings::ALWAYS,
    }
}

/// A segment's word, and whether it is the one chosen with `c`; `None` for what
/// is not a segment.
fn segment_with(c: &Config, target: Target) -> Option<(&'static str, bool)> {
    let shown = match target {
        Target::Mode(mode) => (
            match mode {
                CaptureMode::Window => strings::CAPTURE_WINDOW,
                CaptureMode::Monitor => strings::CAPTURE_MONITOR,
            },
            c.capture.mode == mode,
        ),
        Target::Rate(rate) => (
            match rate {
                RateControl::Cbr => strings::CBR,
                RateControl::Vbr => strings::VBR,
                RateControl::Cqp => strings::CQP,
                RateControl::Qvbr => strings::QVBR,
            },
            c.encode.rate() == rate,
        ),
        Target::Arrange(a) => (
            match a {
                Arrangement::Island => strings::ISLAND,
                Arrangement::Rail => strings::RAIL,
                Arrangement::Docks => strings::DOCKS,
            },
            c.window.arrangement == a,
        ),
        Target::Appearance(a) => (
            match a {
                Appearance::System => strings::WINDOWS,
                Appearance::Dark => strings::DARK,
                Appearance::Light => strings::LIGHT,
            },
            c.look.appearance == a,
        ),
        Target::Meters(runs) => (runs_word(runs), c.studio.meters == runs),
        Target::CanvasRuns(runs) => (runs_word(runs), c.studio.canvas == runs),
        Target::IslandOpens(o) => (
            match o {
                IslandOpens::Click => strings::CLICK,
                IslandOpens::Hover => strings::HOVER,
            },
            c.window.island == o,
        ),
        _ => return None,
    };
    Some(shown)
}

/// The drop on the list, on its way to the page shown: a bead of the
/// cards' own glass on the sky, so the page chosen reads as a piece of the surface
/// beside it, its glyph and name in the accent. Which page it lights.
fn page_pill(p: &mut Painter<'_>, app: &App, l: &SystemLayout, now: Timestamp) -> Option<Page> {
    use glint_ui::pill::{along, liquid};
    let tokens = p.tokens;
    let radius = tokens.shape.radius_sm;
    let rows: Vec<Rect> = l.pages.iter().map(|(_, r)| *r).collect();
    let shown = Page::ALL.iter().position(|x| *x == app.system.page)? as f64;
    let lit = |at: f64| Page::ALL.get(at.round().max(0.0) as usize).copied();
    let bead = |p: &mut Painter<'_>, r: Rect, k: f64| {
        let whole = p.alpha;
        p.alpha = whole * k;
        p.glass_item("page chosen", r, radius, Surface::Card);
        p.alpha = whole;
    };
    if let Some((from, k)) = app.page_pill.fading(tokens, now) {
        if let Some(r) = along(&rows, from) {
            bead(p, r, 1.0 - k);
        }
        if let Some(r) = along(&rows, shown) {
            bead(p, r, k);
        }
        lit(if k < 0.5 { from } else { shown })
    } else {
        // A drop: its front leads, so the page it goes to lights first.
        let span = app.page_pill.span(shown, now, tokens);
        if let Some(r) = liquid(&rows, span, tokens) {
            bead(p, r, 1.0);
        }
        lit(span.1)
    }
}

/// The page's name over its cards, on the open sky, lined up with their edge.
fn title(p: &mut Painter<'_>, app: &App, l: &SystemLayout) {
    let ty = &p.tokens.type_;
    p.text_within(
        "page title",
        app.system.page.name(),
        ty.heading,
        Weight::Light,
        l.title.x,
        l.title.y + l.title.h / 2.0,
        l.title.w,
        Ink::Primary,
        1.0,
    );
}

/// Draws the list and the page.
pub(crate) fn draw(p: &mut Painter<'_>, app: &App, l: &SystemLayout, now: Timestamp) {
    let tokens = p.tokens;
    let (t, s) = (&tokens.layout, &tokens.space);
    let lit = page_pill(p, app, l, now);
    for (page, r) in &l.pages {
        let on = Some(*page) == lit;
        if !on && *page != app.system.page && app.hover == Target::Page(*page) {
            p.fill("page hover", *r, tokens.shape.radius_sm, Ink::Fill, 1.0);
        }
        let cy = r.y + r.h / 2.0;
        let glyph = if on { Ink::Accent } else { Ink::Secondary };
        p.icon(
            "page glyph",
            page.icon(),
            (r.x + s.sm + t.icon / 2.0, cy),
            glyph,
            1.0,
        );
        let ink = if on { Ink::Accent } else { Ink::Primary };
        p.text_within(
            "page name",
            page.name(),
            tokens.type_.body,
            Weight::Regular,
            r.x + s.sm + t.icon + s.sm,
            cy,
            (r.w - 3.0 * s.sm - t.icon).max(0.0),
            ink,
            1.0,
        );
    }
    // The search's chip: lit while the question is open.
    let asking = app.palette.open;
    p.chip(l.search, asking, app.hover == Target::Search);
    let glyph = if asking { Ink::Accent } else { Ink::Secondary };
    p.icon("search icon", Icon::Search, l.search.center(), glyph, 1.0);
    ring(p, app, l, false);
    let mark = p.mark();
    for r in &l.cards {
        p.glass_item("card", *r, tokens.shape.radius_lg, Surface::Card);
    }
    for r in &l.lines {
        p.fill("row line", *r, 0.0, Ink::Line, 1.0);
    }
    rows(p, app, l);
    marks_drawn(p, app, l, now);
    for (target, r) in &l.switches {
        let strength = if crate::able::can(app, *target) {
            1.0
        } else {
            tokens.look.disabled
        };
        let thumb = widgets::Thumb::of(app, *target, switched(app, *target), now);
        widgets::switch(p, *r, thumb, app.hover == *target, strength);
    }
    for (field, r) in &l.fields {
        widgets::field(p, app, *field, *r, 1.0);
    }
    for parts in &l.segments {
        let words: Vec<Segment<'_>> = parts
            .iter()
            .map(|(target, r)| {
                let (word, on) = segment(app, *target);
                Segment {
                    rect: *r,
                    word,
                    on,
                    hover: app.hover == *target,
                }
            })
            .collect();
        let drop = parts
            .first()
            .zip(words.iter().position(|w| w.on))
            .map(|((key, _), on)| app.segmented.drop(*key, on, now, p.tokens));
        widgets::segments(p, &words, 1.0, drop);
    }
    sliders(p, app, l, now);
    keys(p, app, l);
    for (target, r, icon) in &l.buttons {
        let ink = if *target == Target::Release {
            Ink::Accent
        } else {
            Ink::Secondary
        };
        widgets::button(p, *r, *icon, app.hover == *target, ink);
    }
    if let Some(r) = l.folder {
        folder(p, app, r);
    }
    if let Some(at) = l.webhook {
        // Lit while an address is stored; without one, inactive.
        let ink = if app.webhook {
            Ink::Accent
        } else {
            Ink::Secondary
        };
        p.icon("webhook", Icon::Send, at, ink, 1.0);
    }
    if app.system.page == Page::Overlay {
        overlay(p, app, l, now);
    }
    costs(p, app, l);
    space_bars(p, l);
    p.cut_outside(mark, l.view.y, l.view.y + l.view.h);
    // Its name is part of the page: it arrives with the first card and leaves with
    // the rest, so a new page's name crosses the old one's rather than snapping.
    // So is the overlay's canvas at its head, which the cards pass
    // under.
    title(p, app, l);
    if app.system.page == Page::Overlay {
        let whole = p.alpha;
        if !app.overlay.enabled {
            p.alpha = whole * tokens.look.disabled;
        }
        preview(p, app, l.overlay.preview);
        p.alpha = whole;
        play(p, app, l.overlay.play);
    }
    ring(p, app, l, true);
    // A page that has just come in: its cards arrive one after another.
    if arriving(app, now, tokens) {
        let n = l.cards.len();
        let bands: Vec<(f64, (f64, f64))> = l
            .cards
            .iter()
            .enumerate()
            .map(|(i, r)| (r.y, arrival(app, i, n, now, tokens)))
            .collect();
        p.arrive(mark, &bands);
    }
    // The page left goes from where it was, under the one come.
    let page = Some(Open::Page(app.system.page));
    p.present(mark, Slot::Page, page, &app.presence, now);
}

/// The keyboard's place, drawn with what it is round so it arrives,
/// leaves and scrolls with it: the list of pages' and its search's
/// (`page` false), or the page's own. One scrolled under the page's edge goes with
/// its control, cut `space.xs` past the page's view, as far as the ring stands off.
fn ring(p: &mut Painter<'_>, app: &App, l: &SystemLayout, page: bool) {
    let Some(focus) = app.focus else {
        return;
    };
    let Some(&(r, target)) = l.order.iter().find(|(_, t)| t.same(focus)) else {
        return;
    };
    if matches!(target, Target::Page(_) | Target::Search) == page {
        return;
    }
    let tokens = p.tokens;
    let (shape, radius) = l.ringed(target, r, tokens);
    let mark = p.mark();
    p.focus_ring(shape, radius);
    if !pinned(target) {
        let s = tokens.space.xs;
        p.cut_outside(mark, l.view.y - s, l.view.y + l.view.h + s);
    }
}

/// How long card `i` of `n` waits, and how long it takes to arrive, in seconds,
/// when the page came in `by_keys` or not: one after another from the
/// top on the capped stagger, each over `motion.pages.entry_beats`; stepped to with
/// the keys, all at once and faster.
fn entry(i: usize, n: usize, by_keys: bool, tokens: &Tokens) -> (f64, f64) {
    let secs = |beats: f64| tokens.beats(beats).as_secs_f64();
    if by_keys {
        (0.0, secs(tokens.tiers.constant.max_beats))
    } else {
        (
            secs(tokens.stagger.delay_beats(i, n)),
            secs(tokens.motion.pages.entry_beats),
        )
    }
}

/// Whether the page shown is still coming in at `now`.
pub(crate) fn arriving(app: &App, now: Timestamp, tokens: &Tokens) -> bool {
    let Some((at, by_keys)) = app.system.entered else {
        return false;
    };
    // However many cards, the last waits no longer than the stagger's cap.
    let (_, length) = entry(0, 1, by_keys, tokens);
    let wait = if by_keys {
        0.0
    } else {
        tokens.beats(tokens.stagger.cap_beats).as_secs_f64()
    };
    now.saturating_since(at).as_secs_f64() < wait + length
}

/// Card `i` of `n` at `now`: how far it still sits under its place, and
/// how much of it shows. It rises `space.sm` into place on the standard easing as it
/// fades in; with reduced motion it only fades, on the same timing.
pub(crate) fn arrival(
    app: &App,
    i: usize,
    n: usize,
    now: Timestamp,
    tokens: &Tokens,
) -> (f64, f64) {
    let Some((at, by_keys)) = app.system.entered else {
        return (0.0, 1.0);
    };
    let (wait, length) = entry(i, n, by_keys, tokens);
    let t = ((now.saturating_since(at).as_secs_f64() - wait) / length.max(1e-6)).clamp(0.0, 1.0);
    let k = tokens
        .ease(glint_core::tokens::EasingName::Standard)
        .ease(t);
    let rise = if app.reduced { 0.0 } else { tokens.space.sm };
    ((1.0 - k) * rise, k)
}

/// Each changed setting's dot; under the pointer it grows into the glyph that puts
/// it back, on the hover's spring, and shrinks back into the dot when the hand
/// leaves. Under the keyboard it is the glyph.
fn marks_drawn(p: &mut Painter<'_>, app: &App, l: &SystemLayout, now: Timestamp) {
    let tokens = p.tokens;
    let s = &tokens.space;
    for (i, mark) in l.marks.iter().enumerate() {
        let target = Target::Reset(i);
        let h = if app.focus == Some(target) {
            1.0
        } else {
            app.touch.felt(target, now).hover.clamp(0.0, 1.0)
        };
        if h < 1.0 {
            p.fill(
                "changed",
                Rect::centered(mark.dot.0, mark.dot.1, s.sm, s.sm),
                s.sm / 2.0,
                Ink::Accent,
                tokens.look.chosen_edge * (1.0 - h),
            );
        }
        if h > 0.0 {
            // Grown out of the dot's size, or with reduced motion faded in at its
            // own.
            let whole = reset_glyph(mark, tokens);
            let size = if app.reduced {
                whole
            } else {
                s.sm + (whole - s.sm) * h
            };
            p.icon_sized("reset", Icon::Undo, mark.dot, size, Ink::Accent, h);
        }
    }
}

/// Each row's glyph and name.
fn rows(p: &mut Painter<'_>, app: &App, l: &SystemLayout) {
    let tokens = p.tokens;
    let (t, s) = (&tokens.layout, &tokens.space);
    for row in &l.rows {
        let r = row.rect;
        let (_, strength) = row.reads.ink(Ink::Secondary, tokens);
        let (name_ink, name_strength) = row.reads.ink(Ink::Primary, tokens);
        // A tall row's name sits level with its first line of controls.
        let cy = r.y + r.h.min(t.setting) / 2.0;
        if row.game {
            let place = Rect::centered(r.x + t.icon / 2.0, cy, t.icon, t.icon);
            crate::clips_view::emblem(p, app, &row.name, place, 1.0);
        } else if let Some(icon) = row.icon {
            p.icon(
                "row glyph",
                icon,
                (r.x + t.icon / 2.0, cy),
                Ink::Secondary,
                strength,
            );
        }
        // A name without a glyph starts where the row does, level with the card's
        // hairlines.
        let nx = if row.game || row.icon.is_some() {
            r.x + t.icon + s.sm
        } else {
            r.x
        };
        // Names stop short of the control column.
        let end = r.x + r.w - t.control.min(r.w * 0.55) - s.md;
        p.text_within(
            "row name",
            &row.name,
            tokens.type_.body,
            Weight::Regular,
            nx,
            cy,
            (end - nx).max(0.0),
            name_ink,
            name_strength,
        );
    }
}

fn sliders(p: &mut Painter<'_>, app: &App, l: &SystemLayout, now: Timestamp) {
    let tokens = p.tokens;
    let s = &tokens.space;
    let c = &app.config;
    for (dial, track) in &l.sliders {
        let reads = Reads::unless(dial.live(c), Reads::Disabled);
        let (_, strength) = reads.ink(Ink::Line, tokens);
        if let Dial::Gain(_) = dial {
            // Unity gain is marked, so a track can be put back where it started.
            let unity = track.x + track.w * 0.5;
            p.fill(
                "unity",
                Rect::new(unity - 0.5, track.y + track.h / 2.0 - s.sm, 1.0, 2.0 * s.sm),
                0.0,
                Ink::Line,
                strength,
            );
        }
        let grip = crate::view::Grip::of(app, Target::Dial(*dial, 0.0), now);
        p.slider(*track, dial.fraction(c), reads, grip);
    }
    for (dial, r) in &l.values {
        let text = match dial {
            Dial::Buffer => crate::clips_view::length_text(u64::from(c.buffer.seconds) * 1000),
            Dial::Memory => memory_text(c.buffer.max_mb),
            Dial::Keep => crate::clips_view::length_text(u64::from(c.buffer.keep_seconds) * 1000),
            _ => continue,
        };
        right_aligned(p, "dial value", &text, *r, Ink::Primary);
    }
}

fn keys(p: &mut Painter<'_>, app: &App, l: &SystemLayout) {
    for (i, cap) in &l.binds {
        let setting = app.system.binding.as_ref().filter(|(b, _)| b == i);
        let text = match setting {
            Some((_, pending)) => pending.as_str(),
            None => combo(&app.config.hotkeys, *i),
        };
        // Another app holds the combination: the keys show faint, with the failed mark.
        let ok = setting.is_some() || app.taken(HOTKEYS[*i].0).is_none();
        keycap(
            p,
            *cap,
            text,
            setting.is_some(),
            ok,
            app.hover == Target::Bind(*i),
        );
        if !ok {
            taken_mark(p, *cap);
        }
    }
    for (i, r) in &l.lengths {
        let target = Target::Length(*i);
        let reads = Reads::unless(crate::able::can(app, target), Reads::Disabled);
        p.chip(*r, false, app.hover == target);
        let text = crate::clips_view::length_text(u64::from(app.length(*i)) * 1000);
        p.alpha = reads.ink(Ink::Primary, p.tokens).1;
        p.centered("save length", &text, *r, Ink::Primary);
        p.alpha = 1.0;
    }
}

/// The room taken, in figures at the row's end; a game's beside a bar that shows its
/// share of the largest's.
fn space_bars(p: &mut Painter<'_>, l: &SystemLayout) {
    let s = &p.tokens.space;
    let (thick, gap) = (s.xs, s.md);
    let texts: Vec<String> = (l.spaces.iter())
        .map(|(bytes, _, _)| crate::clips_view::size_text(*bytes))
        .collect();
    let size = p.tokens.type_.body;
    let figures = (texts.iter())
        .map(|t| p.text_width(t, size, Weight::Regular))
        .fold(0.0, f64::max);
    for ((_, share, r), text) in l.spaces.iter().zip(&texts) {
        right_aligned(p, "space", text, *r, Ink::Primary);
        let room = (r.w - figures - gap).max(0.0);
        let bar = Rect::new(r.x, r.y + (r.h - thick) / 2.0, room * share, thick);
        if bar.w > 0.0 {
            p.fill("space bar", bar, thick / 2.0, Ink::Secondary, 1.0);
        }
    }
}

fn folder(p: &mut Painter<'_>, app: &App, r: Rect) {
    let tokens = p.tokens;
    let (t, s) = (&tokens.layout, &tokens.space);
    let radius = tokens.shape.radius_sm;
    p.ground("folder", r, radius, app.hover == Target::Folder);
    p.icon(
        "folder glyph",
        Icon::Folder,
        (r.x + s.sm + t.icon / 2.0, r.y + r.h / 2.0),
        Ink::Secondary,
        1.0,
    );
    let x = r.x + s.sm + t.icon + s.sm;
    p.text_within(
        "folder path",
        &app.folder,
        tokens.type_.body,
        Weight::Regular,
        x,
        r.y + r.h / 2.0,
        (r.x + r.w - s.sm - x).max(0.0),
        Ink::Primary,
        1.0,
    );
}

/// An overlay event's glyph, as its chip on the overlay shows it.
fn event_icon(name: &str) -> Icon {
    match name {
        "pressed" => Icon::Press,
        "saved" => Icon::Clips,
        "failed" => Icon::Failed,
        "screenshot" => Icon::Image,
        "armed" => Icon::Target,
        "retarget" => Icon::Retarget,
        "wrong_target" => Icon::WrongTarget,
        "display" => Icon::Display,
        "ready" => Icon::Ready,
        "reset" => Icon::Cold,
        "mic" => Icon::MicOff,
        "webcam" => Icon::Camera,
        "silent" => Icon::Silent,
        "low_disk" => Icon::Disk,
        "dropped" => Icon::Dropped,
        _ => Icon::Stalled,
    }
}

/// The overlay page's own controls (its switches are drawn with the rest).
fn overlay(p: &mut Painter<'_>, app: &App, l: &SystemLayout, now: Timestamp) {
    let tokens = p.tokens;
    let o = &app.overlay;
    let ov = &l.overlay;
    // Off, the rest stays in view, dimmed, and takes no input.
    let dim = if o.enabled { 1.0 } else { tokens.look.disabled };
    let whole = p.alpha;
    p.alpha = whole * dim;
    // The interact keys' keycap: what is held, as the hotkeys show theirs.
    let holding = app.system.holding.as_deref();
    keycap(
        p,
        ov.interact,
        holding.unwrap_or(&o.interact),
        holding.is_some(),
        true,
        app.hover == Target::InteractKeys,
    );
    for (knob, track) in &ov.knobs {
        let grip = crate::view::Grip::of(app, Target::Knob(*knob, 0.0), now);
        p.slider(*track, f64::from(knob.fraction(o)), Reads::Live, grip);
    }
    for (knob, r) in &ov.values {
        let value = knob.get(o);
        let text = match knob {
            Knob::Seconds => format!("{value:.1} {}", strings::SECONDS),
            Knob::Size | Knob::Opacity => {
                format!("{} {}", (value * 100.0).round(), strings::PERCENT)
            }
        };
        right_aligned(p, "knob value", &text, *r, Ink::Primary);
    }
    p.alpha = whole;
}

/// What the overlay page's canvas shows: the edited game's last frame, live while
/// Studio reads it, else its reference frame; `None` before any game.
pub(crate) fn overlay_backdrop(app: &App) -> Option<&glint_ui::scene::Picture> {
    app.game_frame
        .as_ref()
        .or(app.reference.as_ref().and_then(|(_, r)| r.as_ref()))
}

/// The canvas: the game's last frame in the light, with the overlay in
/// its corner. The overlay is the real one, settled with a sample (the HUD, a
/// written save and two of the events that show), at its true size against the
/// display it goes on. A quadrant under the pointer lights: clicking it
/// moves the overlay there.
fn preview(p: &mut Painter<'_>, app: &App, r: Rect) {
    let tokens = p.tokens;
    let o = &app.overlay;
    let radius = tokens.shape.radius_lg;
    match overlay_backdrop(app) {
        Some(picture) => p.picture(false, "canvas", r, 0.0, radius, picture, 1.0),
        None => p.fill("canvas", r, radius, Ink::Fill, 1.0),
    }
    // Its edge is light, as Studio's canvas's.
    p.lit_edge("canvas edge", r, radius);
    if let Target::Corner(corner) = app.hover {
        let (right, bottom) = sides(corner);
        let quarter = Rect::new(
            if right { r.x + r.w / 2.0 } else { r.x },
            if bottom { r.y + r.h / 2.0 } else { r.y },
            r.w / 2.0,
            r.h / 2.0,
        );
        p.fill(
            "canvas hover",
            quarter,
            radius,
            Ink::Fill,
            tokens.look.hover,
        );
    }
    // The real overlay, settled with a sample, drawn as its window draws it and at
    // its true size against the screen it goes on.
    let screen = overlay_display(app).map_or(tokens.layout.preview_screen, |d| d.logical_width());
    let unit = r.w / screen.max(1.0) * f64::from(o.size);
    let sample = glint_overlay::preview::Sample {
        game: game_name(app),
        seconds: app.config.saves().seconds,
        thumbnail: overlay_backdrop(app).cloned(),
    };
    let made_of = made_of(o, &sample);
    let (sw, sh) = glint_overlay::board::stage(tokens, &glint_overlay::preview::shown(o));
    let (right, bottom) = sides(o.corner);
    // Its window reaches the display's corner.
    let (w, h) = (sw * unit, sh * unit);
    let stage = Rect::new(
        if right { r.x + r.w - w } else { r.x },
        if bottom { r.y + r.h - h } else { r.y },
        w,
        h,
    );
    // Cut to the canvas, as its display cuts the overlay's window.
    let frame = Clip { rect: r, radius };
    p.rastered(
        "overlay sample",
        (stage, frame),
        ((sw, sh), made_of),
        &app.overlay_drawn,
        // Built only when the picture is drawn again: it makes the orbit's
        // receding pictures, too much for every frame of the page.
        |scale, fonts| {
            let (board, at, shown) = glint_overlay::preview::sample(o, sample, tokens);
            board.scene(at, tokens, &shown, scale, fonts)
        },
    );
}

/// The canvas's play button: the control's ground on a scrim, as a
/// glyph on a picture sits, so it reads on any frame. Faded by itself while it
/// cannot act, never twice with the canvas.
fn play(p: &mut Painter<'_>, app: &App, r: Rect) {
    let tokens = p.tokens;
    let whole = p.alpha;
    if !crate::able::can(app, Target::PlayOverlay) {
        p.alpha = whole * tokens.look.disabled;
    }
    let round = r.h / 2.0;
    p.fill("play scrim", r, round, Ink::Background, tokens.look.scrim);
    p.ground("play", r, round, app.hover == Target::PlayOverlay);
    p.icon("play glyph", Icon::Play, r.center(), Ink::Secondary, 1.0);
    p.alpha = whole;
}

/// What the overlay's preview is drawn from, folded into one key:
/// everything in the settings that changes the overlay, and the sample.
fn made_of(o: &OverlaySettings, sample: &glint_overlay::preview::Sample) -> u64 {
    use crate::view::{FNV_PRIME, FNV_START};
    let fold = |key: u64, v: u64| (key ^ v).wrapping_mul(FNV_PRIME);
    let words = o
        .hidden
        .iter()
        .chain(std::iter::once(&sample.game))
        .flat_map(|w| w.bytes().chain(std::iter::once(0)));
    let numbers = [
        o.corner as u64,
        u64::from(o.size.to_bits()),
        u64::from(o.opacity.to_bits()),
        u64::from(o.hud),
        u64::from(o.orbit),
        u64::from(o.convergence),
        u64::from(sample.seconds),
        sample.thumbnail.as_ref().map_or(0, |t| t.key),
    ];
    let key = words.fold(FNV_START, |key, b| fold(key, u64::from(b)));
    numbers.into_iter().fold(key, fold)
}

/// The display the overlay shows on, as the service reports it.
pub(crate) fn overlay_display(app: &App) -> Option<&glint_core::ipc::Display> {
    let displays = &app.status.as_ref()?.displays;
    displays
        .iter()
        .find(|d| d.overlay)
        .or_else(|| displays.iter().find(|d| d.primary))
}

/// The game the canvas shows: the captured one, else the edited one's executable.
fn game_name(app: &App) -> String {
    if let Some(target) = app.status.as_ref().and_then(|s| s.target.as_ref()) {
        return target.name.clone();
    }
    app.reference
        .as_ref()
        .map(|(exe, _)| exe.trim_end_matches(".exe").to_owned())
        .unwrap_or_default()
}

/// What each readout's label says.
fn cost_label(cost: Cost) -> &'static str {
    match cost {
        Cost::Encoder => strings::ENCODER_IN_USE,
        Cost::Picture => strings::RENDER,
        Cost::Encode => strings::ENCODE,
        Cost::Load => strings::LOAD,
        Cost::Dropped => strings::DROPPED,
        Cost::Processor => strings::CPU,
        Cost::Memory => strings::MEMORY,
        Cost::Track(_) => "",
    }
}

/// Each readout's reading. A figure is right-aligned on a column the
/// card's figures share, its unit quiet in a column after it, so digits line up down
/// a card (Inter's figures are tabular). No figure: a dash where nothing measures
/// it, an ellipsis while its first sample is awaited, a dash on a faint row while
/// what it measures is not running.
fn costs(p: &mut Painter<'_>, app: &App, l: &SystemLayout) {
    let tokens = p.tokens;
    let (size, gap) = (tokens.type_.body, tokens.space.xs);
    let units = [strings::MILLISECONDS, strings::PERCENT, strings::MEGABYTES];
    let unit_w = units
        .iter()
        .map(|u| p.text_width(u, size, Weight::Regular))
        .fold(0.0, f64::max);
    for (cost, r) in &l.costs {
        let reading = measured(app, *cost);
        // The encoder's line is words, ending at the row's end; a figure ends where
        // the units begin.
        let end = if *cost == Cost::Encoder {
            r.x + r.w
        } else {
            r.x + r.w - unit_w - gap
        };
        let figure = Rect::new(r.x, r.y, (end - r.x).max(0.0), r.h);
        match reading {
            Reading::Value(text, unit) => {
                right_aligned(p, "cost value", &text, figure, Ink::Primary);
                if let Some(unit) = unit {
                    let cy = r.y + r.h / 2.0;
                    p.text(
                        "cost unit",
                        unit,
                        size,
                        Weight::Regular,
                        end + gap,
                        cy,
                        Ink::Secondary,
                        1.0,
                    );
                }
            }
            Reading::Waiting => {
                right_aligned(
                    p,
                    "cost waiting",
                    strings::MEASURING,
                    figure,
                    Ink::Secondary,
                );
            }
            // Not running is told by its row's name, in secondary ink:
            // the dash is the same.
            Reading::Unavailable | Reading::Inactive => {
                right_aligned(p, "cost none", strings::UNKNOWN, figure, Ink::Secondary);
            }
        }
    }
}

/// Text ending at the right edge of `r`, centered on its height; cut short with an
/// ellipsis where it would not fit.
fn right_aligned(p: &mut Painter<'_>, id: &'static str, text: &str, r: Rect, ink: Ink) {
    let size = p.tokens.type_.body;
    let width = p.text_width(text, size, Weight::Regular).min(r.w);
    p.text_within(
        id,
        text,
        size,
        Weight::Regular,
        r.x + r.w - width,
        r.y + r.h / 2.0,
        r.w,
        ink,
        1.0,
    );
}
