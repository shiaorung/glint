//! Tooltips: an icon-only control's name, and its key
//! where it has one, in a small glass pill by it once the pointer has rested on it
//! for `tooltip.delay_beats`. Once one has shown, the next control's shows at once
//! for `tooltip.warm_beats`. A press, a key, a scroll or the pointer leaving puts it
//! away at once. A tip names; it never explains, but for a setting whose name
//! needs knowing its field: its one sentence, wrapped at `tooltip.wrap`, on its name
//! and its control, and where the keyboard's focus comes to rest.
//!
//! Decisions only: the time comes in as `now`, what the pointer is on as a target.

use glint_core::clock::Timestamp;
use glint_core::scene::Shape;
use glint_core::tokens::{EasingName, Tokens};
use glint_ui::scene::{Ink, Rect, Surface};
use glint_ui::strings as s;
use glint_ui::text::Weight;

use crate::about::About;
use crate::app::{App, Full, Tab};
use crate::editor::Tool;
use crate::presence::{Open, Slot};
use crate::view::{Layout, Painter, Target};

/// A control's tip: its name, and the key that does the same; or a setting's
/// sentence.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Tip {
    /// Its one-word name, or a setting's sentence (`strings`).
    pub name: &'static str,
    /// Its key, as printed on the keyboard ("Ctrl+Z"), if it has one.
    pub keys: Option<String>,
    /// Whether `name` is a setting's sentence: wrapped, in the regular weight.
    pub says: bool,
}

impl Tip {
    fn named(name: &'static str) -> Self {
        Self {
            name,
            keys: None,
            says: false,
        }
    }

    fn key(name: &'static str, keys: String) -> Self {
        Self {
            name,
            keys: Some(keys),
            says: false,
        }
    }

    fn says(sentence: &'static str) -> Self {
        Self {
            name: sentence,
            keys: None,
            says: true,
        }
    }
}

/// A chord as Windows writes it: Ctrl, then Shift, then the key, joined by plus.
fn chord(ctrl: bool, shift: bool, key: &str) -> String {
    let mut out = Vec::new();
    if ctrl {
        out.push(s::KEY_CTRL);
    }
    if shift {
        out.push(s::KEY_SHIFT);
    }
    out.push(key);
    out.join(s::KEY_PLUS)
}

/// An Alt chord: Alt, then the key.
fn alt(key: &str) -> String {
    [s::KEY_ALT, key].join(s::KEY_PLUS)
}

/// `target`'s tip, where it is an icon-only control or a setting (or its name)
/// whose name needs knowing its field; `None` for a control that shows its name,
/// and for what is not a control. A glyph that flips with its state is named for
/// what a press does now; a key is shown only where it does what the press does,
/// on this control.
pub fn tip(app: &App, target: Target) -> Option<Tip> {
    if let Some(about) = About::of(target) {
        return Some(Tip::says(about.says_with(app.config.encode.encoder)));
    }
    let letter = |c: &str| chord(false, false, c);
    let named = |on: bool, yes: &'static str, no: &'static str| if on { yes } else { no };
    // A card's F, Delete and F2 act on the chosen card only.
    let chosen = |i: usize| {
        let entry = app.clips.index.entries.get(i);
        entry.is_some_and(|e| app.clips.selected.as_deref() == Some(e.id.as_str()))
    };
    let on_card = |i: usize, name: &'static str, key: &str| {
        if chosen(i) {
            Tip::key(name, letter(key))
        } else {
            Tip::named(name)
        }
    };
    let starred = |i: usize| app.clips.index.entries.get(i).is_some_and(|e| e.favorite);
    let editor = app.editor.as_ref();
    let title = editor.is_some_and(|e| e.title_selection().is_some());
    Some(match target {
        Target::Minimize => Tip::named(s::MINIMIZE),
        Target::Maximize if app.maximized => Tip::named(s::RESTORE),
        Target::Maximize => Tip::named(s::MAXIMIZE),
        Target::FullScreen => {
            let full = app.full == Some(Full::Clip);
            Tip::key(
                named(full, s::EXIT_FULL_SCREEN, s::FULL_SCREEN),
                letter(s::KEY_F11),
            )
        }
        Target::Close => Tip::named(s::CLOSE),
        // The ring saves as the save hotkey does: it shows that key.
        Target::Ring => match app.config.hotkeys.save.trim() {
            "" => Tip::named(s::SAVE),
            keys => Tip::key(s::SAVE, keys.to_owned()),
        },
        // The overlay page's canvas plays the overlay.
        Target::PlayOverlay => Tip::named(s::PREVIEW),
        // Studio.
        Target::Video => Tip::named(s::PAGE_VIDEO),
        Target::Plus | Target::AddScene | Target::AddApp | Target::AddGame(_) => Tip::named(s::ADD),
        // Studio's sources handle is a glyph; System's switch for it has its word.
        Target::Shown(glint_core::config::Panel::Sources) if app.tab == Tab::Studio => {
            Tip::named(s::SOURCES)
        }
        // System's add is a glyph; Studio's pick row has the app's name.
        Target::AddSound(_) if app.tab == Tab::System => Tip::named(s::ADD),
        Target::Eye(i) => {
            let shown = app
                .studio
                .profile
                .sources()
                .get(i)
                .is_none_or(|source| source.visible);
            let name = if shown { s::HIDE } else { s::SHOW };
            // H hides or shows the selected source.
            if app.studio.selected == Some(i) {
                Tip::key(name, letter("H"))
            } else {
                Tip::named(name)
            }
        }
        Target::Reorder(true) => Tip::key(s::FORWARD, chord(true, false, s::KEY_UP)),
        Target::Reorder(false) => Tip::key(s::BACK, chord(true, false, s::KEY_DOWN)),
        Target::Remove => Tip::key(s::REMOVE, letter(s::KEY_DELETE)),
        Target::MoveScene(false) => Tip::named(s::EARLIER),
        Target::MoveScene(true) => Tip::named(s::LATER),
        Target::RemoveScene
        | Target::DropApp(_)
        | Target::DropGame(..)
        | Target::ClearWebhook
        | Target::Tag(_) => Tip::named(s::REMOVE),
        Target::Mask(shape) => Tip::named(match shape {
            Shape::Rect => s::SQUARE,
            Shape::Rounded => s::ROUNDED,
            Shape::Circle => s::CIRCLE,
            Shape::Chamfer => s::CHAMFER,
        }),
        Target::Opacity(_) => Tip::named(s::OPACITY),
        Target::Swatch => Tip::named(s::SOURCE_COLOR),
        Target::Letters => Tip::named(s::SOURCE_TEXT),
        Target::Slides => Tip::named(s::SOURCE_SLIDESHOW),
        Target::Captures => {
            Tip::named(crate::studio_view::kind_name(app.studio.selected_kind()?).1)
        }
        Target::Transform => Tip::named(s::TRANSFORM),
        Target::Mirror(true) => Tip::key(s::MIRROR, letter("M")),
        Target::Mirror(false) => Tip::key(s::FLIP, chord(false, true, "M")),
        Target::Align(_) => Tip::named(s::ALIGN),
        Target::Lock => Tip::key(s::LOCK, letter("L")),
        Target::Look(look) => Tip::named(match look {
            crate::studio::Look::Bold => s::TEXT_BOLD,
            crate::studio::Look::Outline => s::TEXT_OUTLINE,
            crate::studio::Look::Shadow => s::TEXT_SHADOW,
        }),
        Target::Shuffle => Tip::named(s::SLIDES_SHUFFLE),
        Target::Strip(_) => Tip::named(s::SETTINGS),
        Target::StripMute(i) => {
            let muted = app.strips().get(i).is_some_and(|(_, strip)| strip.muted);
            Tip::named(named(muted, s::UNMUTE, s::MUTE))
        }
        Target::Mute(i) => {
            let muted = crate::clips_view::track_mix(app, i).muted;
            Tip::named(named(muted, s::UNMUTE, s::MUTE))
        }
        Target::ListenMute => Tip::named(named(app.listen_muted, s::UNMUTE, s::MUTE)),
        // Clips.
        Target::Search => Tip::key(s::SEARCH, chord(true, false, "K")),
        Target::Kind(glint_core::library::Kind::Clip) => Tip::named(s::CLIPS),
        Target::Kind(glint_core::library::Kind::Export) => Tip::named(s::EXPORTS),
        Target::Starred => Tip::named(s::STARRED),
        Target::Sort => Tip::named(s::SORT),
        Target::SearchClear => Tip::named(s::CLEAR),
        Target::CardStar(i) => on_card(i, named(starred(i), s::UNSTAR, s::STAR), "F"),
        Target::CardKeep(i) => on_card(i, s::KEEP, "K"),
        Target::CardTrash(i) => on_card(i, s::DELETE, s::KEY_DELETE),
        Target::CardRename(i) => on_card(i, s::RENAME, s::KEY_F2),
        Target::ClipStar => {
            let starred = app
                .clips
                .opened
                .as_ref()
                .and_then(|o| app.clips.entry(&o.id))
                .is_some_and(|e| e.favorite);
            Tip::key(named(starred, s::UNSTAR, s::STAR), letter("F"))
        }
        // In the player Delete lifts the timeline's piece, not the clip.
        Target::ClipTrash => Tip::named(s::DELETE),
        Target::CardShare(_) | Target::Send => Tip::named(s::SHARE),
        Target::Undo => Tip::key(s::UNDO, chord(true, false, "Z")),
        Target::PlayerClose | Target::ReviewEnd => Tip::key(s::CLOSE, letter(s::KEY_ESC)),
        Target::PlayPause => {
            let name = if app.playback.transport.playing {
                s::PAUSE
            } else {
                s::PLAY
            };
            Tip::key(name, letter(s::KEY_SPACE))
        }
        // Alt+arrows step the selected title's size where one is, else the piece's
        // speed.
        Target::PieceSpeed(true) if !title => Tip::key(s::FASTER, alt(s::KEY_UP)),
        Target::PieceSpeed(false) if !title => Tip::key(s::SLOWER, alt(s::KEY_DOWN)),
        Target::PieceSpeed(true) => Tip::named(s::FASTER),
        Target::PieceSpeed(false) => Tip::named(s::SLOWER),
        // Ctrl+D dissolves the cut nearest the playhead; a press opens this one's.
        Target::Transition(_) => Tip::named(s::TRANSITION),
        Target::TransitionLength(true) => Tip::named(s::LONGER),
        Target::TransitionLength(false) => Tip::named(s::SHORTER),
        Target::TitleSize(true) if title => Tip::key(s::BIGGER, alt(s::KEY_UP)),
        Target::TitleSize(false) if title => Tip::key(s::SMALLER, alt(s::KEY_DOWN)),
        Target::TitleSize(true) => Tip::named(s::BIGGER),
        Target::TitleSize(false) => Tip::named(s::SMALLER),
        Target::AddTag => Tip::key(s::TAG, letter("T")),
        // A digit solos its track, the first nine.
        Target::Solo(i) if i < 9 => Tip::key(s::SOLO, (i + 1).to_string()),
        Target::Solo(_) => Tip::named(s::SOLO),
        // The render's button shows its word until it runs: then a stop, then a
        // check, each the same press as Ctrl+E.
        Target::Export => match editor.and_then(|e| e.export) {
            Some(x) if x.done_at.is_some() => Tip::key(s::EXPORT, chord(true, false, "E")),
            Some(x) if !x.failed => Tip::key(s::STOP, chord(true, false, "E")),
            _ => return None,
        },
        Target::Tool(tool) => match tool {
            Tool::Undo => Tip::key(s::UNDO, chord(true, false, "Z")),
            Tool::Redo => Tip::key(s::REDO, chord(true, false, "Y")),
            Tool::Razor => Tip::key(s::SPLIT, letter("C")),
            Tool::Snap => Tip::key(s::SNAP, letter("S")),
            Tool::Marker => Tip::key(s::MARKER, letter("M")),
            Tool::Title => Tip::key(s::TITLE, chord(true, false, "T")),
            Tool::Lift => Tip::key(s::DELETE, letter(s::KEY_DELETE)),
            Tool::Ripple => Tip::key(s::RIPPLE, chord(false, true, s::KEY_DELETE)),
            Tool::Scale => Tip::key(s::SMART_SCALE, letter("W")),
            Tool::In | Tool::Out => return None,
        },
        Target::Uncrop => Tip::named(s::WHOLE),
        Target::Crop => Tip::named(s::CROP),
        Target::Webcam => Tip::named(s::SOURCE_CAMERA),
        Target::CardCopy(_) | Target::Copy => Tip::named(s::COPY),
        Target::CardReveal(_) | Target::Reveal => Tip::named(s::REVEAL),
        // System.
        Target::Reset(_) => Tip::named(s::RESET),
        Target::Folder => Tip::named(s::FOLDER),
        Target::Logs => Tip::named(s::LOGS),
        Target::PasteWebhook => Tip::named(s::PASTE),
        Target::Release => Tip::named(s::UPDATE),
        Target::News => Tip::named(s::WHATS_NEW),
        // Its word is on it; why it cannot act is not.
        Target::Update if !crate::able::can(app, target) => Tip::says(s::UPDATE_WAITS),
        _ => return None,
    })
}

/// How a tip comes.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Way {
    /// After `tooltip.delay_beats`.
    #[default]
    Delayed,
    /// At once: another had just shown.
    AtOnce,
    /// Pressed, or a key or scroll came: not until the pointer leaves it.
    Hushed,
}

/// The tooltip's timing: what the pointer rests on, and since when.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Tooltip {
    /// The control with a tip the pointer is on, and when it came there.
    pub on: Option<(Target, Timestamp)>,
    /// How its tip comes.
    way: Way,
    /// When the last tip shown went away.
    pub left: Option<Timestamp>,
}

impl Tooltip {
    /// The pointer is on `target` at `now` (`None`: on nothing with a tip).
    pub fn point(&mut self, target: Option<Target>, now: Timestamp, tokens: &Tokens) {
        let same = match (self.on, target) {
            // A slider's value moves under the pointer; it is the same control.
            (Some((a, _)), Some(b)) => a.same(b),
            (None, None) => true,
            _ => false,
        };
        if same {
            return;
        }
        if self.shown(now, tokens) > 0.0 {
            self.left = Some(now);
        }
        let warm = self
            .left
            .is_some_and(|at| now.saturating_since(at) < tokens.beats(tokens.tooltip.warm_beats));
        self.on = target.map(|t| (t, now));
        self.way = if target.is_some() && warm {
            Way::AtOnce
        } else {
            Way::Delayed
        };
    }

    /// A press, a key or a scroll at `now`: the tip goes at once, and stays away
    /// until the pointer moves to another control.
    pub fn hush(&mut self, now: Timestamp, tokens: &Tokens) {
        if self.shown(now, tokens) > 0.0 {
            self.left = Some(now);
        }
        self.way = Way::Hushed;
    }

    /// The control whose tip shows or is on its way: none once hushed.
    pub fn tip(&self) -> Option<Target> {
        self.on
            .filter(|_| self.way != Way::Hushed)
            .map(|(target, _)| target)
    }

    /// When its tip starts to show.
    fn start(&self, tokens: &Tokens) -> Option<Timestamp> {
        let (_, since) = self.on?;
        match self.way {
            Way::Delayed => Some(since + tokens.beats(tokens.tooltip.delay_beats)),
            Way::AtOnce => Some(since),
            Way::Hushed => None,
        }
    }

    /// How much of its tip shows at `now`, 0 to 1: nothing before the delay, then
    /// in over `tooltip.fade_beats`.
    pub fn shown(&self, now: Timestamp, tokens: &Tokens) -> f64 {
        let Some(start) = self.start(tokens) else {
            return 0.0;
        };
        if now < start {
            return 0.0;
        }
        let fade = tokens.beats(tokens.tooltip.fade_beats).as_secs_f64();
        let t = now.saturating_since(start).as_secs_f64() / fade.max(1e-6);
        tokens.ease(EasingName::Standard).ease(t.clamp(0.0, 1.0))
    }

    /// Whether it is still on its way at `now`: waiting for the delay, or fading in.
    pub fn animating(&self, now: Timestamp, tokens: &Tokens) -> bool {
        self.start(tokens)
            .is_some_and(|start| now < start + tokens.beats(tokens.tooltip.fade_beats))
    }
}

/// The tip over everything, and the one going: it fades out from where
/// it was.
pub(crate) fn draw(p: &mut Painter<'_>, app: &App, layout: &Layout, now: Timestamp) {
    let start = p.len();
    let drawn = pill(p, app, layout, now);
    p.present(start, Slot::Tip, drawn, &app.presence, now);
}

/// The tip: a glass pill under the control (over it near the window's foot), its
/// name and then its key, kept `space.sm` inside the window; a setting's sentence
/// wrapped in it. What it is, if drawn.
fn pill(p: &mut Painter<'_>, app: &App, layout: &Layout, now: Timestamp) -> Option<Open> {
    let tokens = p.tokens;
    let shown = app.tooltip.shown(now, tokens);
    if shown <= 0.0 {
        return None;
    }
    let (target, _) = app.tooltip.on?;
    let tip = tip(app, target)?;
    // The control under the pointer, else the one the keyboard rests on.
    let (px, py) = app.pointer;
    let control = layout
        .region_at(px, py)
        .filter(|_| layout.hit(px, py).same(target))
        .or_else(|| {
            let keyed = layout.order.iter().find(|(_, t)| t.same(target));
            keyed.map(|(r, _)| *r)
        })?;
    if tip.says {
        sentence(
            p,
            layout,
            control,
            &tip,
            shown,
            matches!(target, Target::About(_)),
        );
        return Some(Open::Tip(target));
    }
    let (sp, ty) = (&tokens.space, &tokens.type_);
    let name_w = p.text_width(tip.name, ty.label, Weight::Medium);
    let keys_w = tip
        .keys
        .as_deref()
        .map(|k| p.text_width(k, ty.label, Weight::Regular));
    let w = 2.0 * sp.sm + name_w + keys_w.map_or(0.0, |k| sp.sm + k);
    let h = ty.label * ty.line + 2.0 * sp.xs;
    let r = placed(layout, control, (w, h), tokens, false);
    let whole = p.alpha;
    p.alpha = whole * shown;
    p.glass_item("tooltip", r, h / 2.0, Surface::Popover);
    let mid = r.y + r.h / 2.0;
    p.text(
        "tooltip name",
        tip.name,
        ty.label,
        Weight::Medium,
        r.x + sp.sm,
        mid,
        Ink::Primary,
        1.0,
    );
    let after = r.x + sp.sm + name_w;
    if let Some(keys) = tip.keys.as_deref() {
        p.text(
            "tooltip keys",
            keys,
            ty.label,
            Weight::Regular,
            after + sp.sm,
            mid,
            Ink::Secondary,
            1.0,
        );
    }
    p.alpha = whole;
    Some(Open::Tip(target))
}

/// A tip `size` big by `control`: under it, else over it near the window's foot;
/// centered on it, or from its left where it is a name (a sentence reads from where
/// the name does); kept `space.sm` inside the window.
fn placed(layout: &Layout, control: Rect, size: (f64, f64), tokens: &Tokens, name: bool) -> Rect {
    let sp = &tokens.space;
    let (w, h) = size;
    let (ww, wh) = layout.size;
    let below = control.y + control.h + sp.xs;
    let y = if below + h <= wh - sp.sm {
        below
    } else {
        control.y - sp.xs - h
    };
    let x = if name {
        control.x
    } else {
        control.x + control.w / 2.0 - w / 2.0
    };
    let x = x.min(ww - sp.sm - w).max(sp.sm);
    Rect::new(x, y.max(sp.sm), w, h)
}

/// A setting's sentence in the tip's glass, wrapped at `tooltip.wrap`:
/// regular weight, `space.sm` all round, corners a control's.
fn sentence(
    p: &mut Painter<'_>,
    layout: &Layout,
    control: Rect,
    tip: &Tip,
    shown: f64,
    name: bool,
) {
    let tokens = p.tokens;
    let (sp, ty) = (&tokens.space, &tokens.type_);
    let room = (tokens.tooltip.wrap - 2.0 * sp.sm).max(0.0);
    let lines = wrap(tip.name, room, |t| {
        p.text_width(t, ty.label, Weight::Regular)
    });
    let widest = lines
        .iter()
        .map(|line| p.text_width(line, ty.label, Weight::Regular))
        .fold(0.0, f64::max);
    let line_h = ty.label * ty.line;
    let size = (
        widest + 2.0 * sp.sm,
        lines.len() as f64 * line_h + 2.0 * sp.sm,
    );
    let r = placed(layout, control, size, tokens, name);
    let whole = p.alpha;
    p.alpha = whole * shown;
    p.glass_item("tooltip", r, tokens.shape.radius_sm, Surface::Popover);
    for (i, line) in lines.iter().enumerate() {
        let mid = r.y + sp.sm + (i as f64 + 0.5) * line_h;
        p.text(
            "tooltip line",
            line,
            ty.label,
            Weight::Regular,
            r.x + sp.sm,
            mid,
            Ink::Primary,
            1.0,
        );
    }
    p.alpha = whole;
}

/// `text` broken at its spaces into lines no wider than `width` by `measure`; a
/// word wider than that has a line of its own.
pub(crate) fn wrap(text: &str, width: f64, mut measure: impl FnMut(&str) -> f64) -> Vec<&str> {
    let mut lines = Vec::new();
    let (mut start, mut end) = (0, 0);
    let breaks = text.match_indices(' ').map(|(i, _)| i);
    for at in breaks.chain(std::iter::once(text.len())) {
        if end > start && measure(&text[start..at]) > width {
            lines.push(&text[start..end]);
            start = end + 1;
        }
        end = at;
    }
    if start < text.len() {
        lines.push(&text[start..]);
    }
    lines
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ms(n: u64) -> Timestamp {
        Timestamp::from_nanos(n * 1_000_000)
    }

    #[test]
    fn a_tip_waits_a_beat_fades_in_and_the_next_comes_at_once() {
        let tokens = Tokens::builtin();
        let delay = tokens.beats(tokens.tooltip.delay_beats).as_millis() as u64;
        let fade = tokens.beats(tokens.tooltip.fade_beats).as_millis() as u64;
        let mut t = Tooltip::default();
        t.point(Some(Target::Close), ms(0), &tokens);
        assert_eq!(t.shown(ms(delay - 1), &tokens), 0.0);
        assert!(t.animating(ms(delay - 1), &tokens), "waiting");
        let rising = t.shown(ms(delay + fade / 2), &tokens);
        assert!(rising > 0.0 && rising < 1.0, "{rising}");
        assert_eq!(t.shown(ms(delay + fade), &tokens), 1.0);
        assert!(!t.animating(ms(delay + fade), &tokens));
        // To the next control: at once, from nothing.
        let next = ms(delay + fade + 100);
        t.point(Some(Target::Minimize), next, &tokens);
        assert_eq!(t.way, Way::AtOnce);
        assert!(t.shown(next + std::time::Duration::from_millis(fade), &tokens) > 0.99);
        // Off every control, then on one long after: a beat's wait again.
        t.point(None, ms(5_000), &tokens);
        assert_eq!(t.shown(ms(5_000), &tokens), 0.0);
        t.point(Some(Target::Close), ms(9_000), &tokens);
        assert_eq!(t.way, Way::Delayed);
        assert_eq!(t.shown(ms(9_000 + delay / 2), &tokens), 0.0);
    }

    #[test]
    fn a_press_puts_it_away_until_the_pointer_moves_on() {
        let tokens = Tokens::builtin();
        let mut t = Tooltip::default();
        t.point(Some(Target::Close), ms(0), &tokens);
        assert_eq!(t.shown(ms(2_000), &tokens), 1.0);
        t.hush(ms(2_000), &tokens);
        assert_eq!(t.shown(ms(2_001), &tokens), 0.0);
        assert!(!t.animating(ms(2_001), &tokens));
        // Still on it: still away.
        t.point(Some(Target::Close), ms(2_100), &tokens);
        assert_eq!(t.shown(ms(5_000), &tokens), 0.0);
        // On another: at once, as one had just shown.
        t.point(Some(Target::Minimize), ms(2_200), &tokens);
        assert_eq!(t.way, Way::AtOnce);
        assert!(t.shown(ms(2_400), &tokens) > 0.0);
    }

    #[test]
    fn a_sentence_wraps_at_its_spaces_and_a_long_word_keeps_a_line() {
        // Each letter and space one unit wide.
        let width = |t: &str| t.chars().count() as f64;
        assert_eq!(wrap("one two three", 7.0, width), ["one two", "three"]);
        assert_eq!(wrap("one two three", 13.0, width), ["one two three"]);
        assert_eq!(
            wrap("one enormous two", 4.0, width),
            ["one", "enormous", "two"]
        );
        assert_eq!(wrap("", 4.0, width), Vec::<&str>::new());
    }

    /// at most two lines at label size in a tip `tooltip.wrap` wide, for
    /// every setting's sentence, in the font the app ships.
    #[test]
    fn every_setting_s_sentence_fits_two_lines() {
        let tokens = Tokens::builtin();
        let mut fonts = glint_ui::text::Fonts::embedded();
        let ty = &tokens.type_;
        let room = tokens.tooltip.wrap - 2.0 * tokens.space.sm;
        let mut measure = |t: &str| {
            let run = fonts.layout(t, ty.label as f32, Weight::Regular, ty.line as f32, 1.0);
            f64::from(run.width)
        };
        let encoders = [
            glint_core::config::EncoderChoice::Auto,
            glint_core::config::EncoderChoice::X264,
        ];
        for about in crate::about::ALL {
            for encoder in encoders {
                let says = about.says_with(encoder);
                let lines = wrap(says, room, &mut measure);
                assert!(lines.len() <= 2, "{about:?} {encoder:?}: {lines:?}");
                assert!(!says.is_empty());
            }
        }
    }

    #[test]
    fn chords_are_written_as_windows_writes_them() {
        assert_eq!(alt(s::KEY_UP), "Alt+\u{2191}");
        assert_eq!(chord(true, false, "Z"), "Ctrl+Z");
        assert_eq!(chord(false, true, s::KEY_DELETE), "Shift+Delete");
        assert_eq!(chord(false, false, s::KEY_SPACE), "Space");
    }
}
