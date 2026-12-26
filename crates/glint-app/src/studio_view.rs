//! Studio's panels. One list holds
//! every source once. Its first line is which game's look is edited: the game's
//! name (which opens the games to choose from), the button to its video, and at the
//! end the button that adds a source. Then a row per source, front to back, and the
//! sources that are only sound. A picture source's row has its glyph, its name and
//! its eye; a sound's has its meter and fader on one decibel axis, its gain, its
//! mute, the button to its settings and the clip tracks it is in. The game is both,
//! on one row. The selected source's shape, opacity, layer and removal sit in a lens
//! beside it on the canvas. Laid out for the arrangement chosen and drawn here,
//! pure; what each control does is `app::studio_tab`'s and `app::mixer`'s.
//!
//! What is chosen once and left opens from a button, in a popover over
//! everything: the games to edit, the sources to add, the game's size and rate and
//! the live preview's, a strip's mono, balance, delay and whether it is shared.
//!
//! Closed, the canvas takes its stage, `studio.stage` of the content, and
//! the sources fold into a glass handle on its foot, half on it, which
//! holds their glyph and a meter of what the clip hears. Pressed, the handle's glass
//! grows into the list as the canvas makes room, on one spring, and back.
//!
//! Open, Island, the list is a lens at the content's foot, as tall as its rows (up to
//! half the room) and as wide as the canvas above it, or wider where a row needs it
//! to keep to one line; the canvas takes the rest, as large as it fits. Rail and
//! Docks, the list is docked under the canvas, across the content. The list scrolls
//! when its rows are taller than its room.

use crate::field::Field;
use glint_core::clock::Timestamp;
use glint_core::config::{Arrangement, Panel};
use glint_core::scene::{Kind, Shape};
use glint_core::tokens::Tokens;
use glint_ui::icons::Icon;
use glint_ui::scene::{Ink, Picture, Rect, Surface};
use glint_ui::strings;
use glint_ui::text::Weight;

use crate::able::Reads;
use crate::app::{App, Popover, SHAPES};
use crate::presence::{Open, Slot};
use crate::studio::PREVIEWS;
use crate::view::{Painter, Target};
use glint_core::mixer::{Source, TRACKS};
use glint_ui::meter::{Needles, Side};

/// A picture source's part of its row.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct SourceRow {
    /// The source's index in the profile (back to front).
    pub index: usize,
    /// Its glyph, name and eye: a press selects it, and lifts it to change layer.
    pub row: Rect,
    /// Show or hide.
    pub eye: Rect,
}

/// A sound's part of its row.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct StripRow {
    /// The strip's place in `App::strips`.
    pub index: usize,
    /// The whole row, both lines when it wraps.
    pub row: Rect,
    /// Its glyph and name, for a source that is only sound. The game's row is
    /// named by its picture.
    pub name: Option<Rect>,
    /// The decibel axis: the meter, and the fader's travel.
    pub axis: Rect,
    /// Mute.
    pub mute: Rect,
    /// Opens its settings.
    pub settings: Rect,
    /// A button for each of the clip's tracks in use, 1 to 6; empty for a track
    /// not in use.
    pub tracks: [Rect; TRACKS as usize],
}

/// Studio's open popover, placed: the games to edit, the sources to
/// add, the game's video, or a strip's settings.
#[derive(Clone, Debug, Default)]
pub struct PopoverLayout {
    /// Its glass.
    pub rect: Rect,
    /// Each row's one-word label and where it starts (x, center y).
    pub labels: Vec<(&'static str, (f64, f64))>,
    /// Its fields.
    pub fields: Vec<(Field, Rect)>,
    /// The cold glyphs beside the output's labels.
    pub cold: Vec<Rect>,
    /// The live preview's choices (an index into `studio::PREVIEWS`).
    pub previews: Vec<(usize, Rect)>,
    /// The strip's mono switch.
    pub mono: Option<Rect>,
    /// The game's strip with no game edited: everything the PC plays, with the
    /// desktop.
    pub desktop: Option<Rect>,
    /// The strip's balance slider.
    pub balance: Option<Rect>,
    /// The strip's choice: shared (`false`) or the game's own.
    pub links: Vec<(bool, Rect)>,
    /// The strip's tracks, all six, by its place in `App::strips`.
    pub routes: Vec<(usize, u8, Rect)>,
    /// Each game to edit (an index into [`App::studio_games`]).
    pub games: Vec<(usize, Rect)>,
    /// Each kind of source that can be added.
    pub adds: Vec<(Kind, Rect)>,
    /// Each app whose window can be added (an index into
    /// `Studio::addable_windows`).
    pub windows: Vec<(usize, Rect)>,
    /// The video capture devices that can be added, by their place in that list.
    pub devices: Vec<(usize, Rect)>,
    /// The displays that can be added (an index into `Studio::addable_displays`).
    pub displays: Vec<(usize, Rect)>,
    /// What the selected source can capture (an index into `Studio::captures`).
    pub captures: Vec<(usize, Rect)>,
    /// The camera's switch: a video of its own too.
    pub separate: Option<Rect>,
    /// The add popover's Sound, while an app with sound open can be recorded.
    pub sound: Option<Rect>,
    /// The apps whose sound can be recorded (an index into `App::addable_sounds`).
    pub sounds: Vec<(usize, Rect)>,
    /// The color picker's square: saturation across, value up.
    pub shade: Option<Rect>,
    /// The color picker's hue strip.
    pub hue: Option<Rect>,
    /// A text source's words.
    pub words: Option<Rect>,
    /// A text source's looks, each a switch.
    pub looks: Vec<(crate::studio::Look, Rect)>,
    /// A slideshow's paces, ms, each a segment.
    pub paces: Vec<(u32, Rect)>,
    /// A slideshow's shuffle switch.
    pub shuffle: Option<Rect>,
    /// The shown scene's name.
    pub scene_name: Option<Rect>,
    /// The shown scene's buttons: earlier, later, remove.
    pub scene_tools: Option<[Rect; 3]>,
    /// Which of them can act: one that cannot is drawn faint and takes no pointer.
    pub scene_tools_live: [bool; 3],
    /// The selection's mirrors: left for right, upside down.
    pub mirrors: Vec<(bool, Rect)>,
    /// Where its picture is held in its box, a 3 by 3 grid, while it has one.
    pub aligns: Vec<(glint_core::scene::Anchor, Rect)>,
    /// Its lock's switch.
    pub lock: Option<Rect>,
    /// Names whose sentence a rest on them shows.
    pub abouts: Vec<(Rect, crate::about::About)>,
}

impl PopoverLayout {
    /// The keyboard's order: its controls as they read. A field is one stop, its
    /// menu opened from there; a name that only says its sentence is none.
    pub fn order(&self) -> Vec<(Rect, Target)> {
        let mut out = self.regions();
        out.retain(|(_, t)| !matches!(t, Target::About(_) | Target::Open(_) | Target::None));
        reading(out)
    }

    /// What the keyboard's ring goes round for `target`, laid out at `r`, and its
    /// corners: the control as it is drawn. A field whole, its chevron with it; a
    /// switch's pill rather than its line.
    fn ringed(&self, target: Target, r: Rect, tokens: &Tokens) -> (Rect, f64) {
        let whole = match target {
            Target::Mono
            | Target::DesktopSound
            | Target::SeparateFile
            | Target::Shuffle
            | Target::Look(_)
            | Target::Lock => {
                let pill = crate::widgets::switch_track(switch_place(r, tokens), tokens);
                return (pill, pill.h / 2.0);
            }
            Target::Field(field) => self.fields.iter().find(|(f, _)| *f == field),
            _ => None,
        };
        (whole.map_or(r, |(_, r)| *r), ring_round(target, tokens))
    }

    /// Its controls, which take the pointer over whatever is under them.
    pub fn regions(&self) -> Vec<(Rect, Target)> {
        // Names first, under the controls.
        let mut out: Vec<(Rect, Target)> = self
            .abouts
            .iter()
            .map(|(r, about)| (*r, Target::About(*about)))
            .collect();
        // A field takes a caret over its body; its chevron opens its menu. One
        // without a menu is all body.
        for (field, r) in &self.fields {
            if !field.has_menu() {
                out.push((*r, Target::Field(*field)));
                continue;
            }
            let body = Rect::new(r.x, r.y, (r.w - r.h).max(0.0), r.h);
            out.push((body, Target::Field(*field)));
            out.push((
                Rect::new(r.x + r.w - r.h, r.y, r.h, r.h),
                Target::Open(*field),
            ));
        }
        for (across, r) in &self.mirrors {
            out.push((*r, Target::Mirror(*across)));
        }
        for (align, r) in &self.aligns {
            out.push((*r, Target::Align(*align)));
        }
        if let Some(r) = self.lock {
            out.push((r, Target::Lock));
        }
        for (j, r) in &self.previews {
            out.push((*r, Target::Preview(*j)));
        }
        if let Some(r) = self.mono {
            out.push((r, Target::Mono));
        }
        if let Some(r) = self.desktop {
            out.push((r, Target::DesktopSound));
        }
        if let Some(r) = self.balance {
            out.push((r, Target::Balance(0.0)));
        }
        for (own, r) in &self.links {
            out.push((*r, Target::Link(*own)));
        }
        for (i, k, r) in &self.routes {
            out.push((*r, Target::Route(*i, *k)));
        }
        for (i, r) in &self.games {
            out.push((*r, Target::Choose(*i)));
        }
        for (kind, r) in &self.adds {
            out.push((*r, Target::Add(*kind)));
        }
        for (i, r) in &self.windows {
            out.push((*r, Target::AddWindow(*i)));
        }
        for (i, r) in &self.devices {
            out.push((*r, Target::AddDevice(*i)));
        }
        for (i, r) in &self.displays {
            out.push((*r, Target::AddDisplay(*i)));
        }
        for (i, r) in &self.captures {
            out.push((*r, Target::Capture(*i)));
        }
        if let Some(r) = self.separate {
            out.push((r, Target::SeparateFile));
        }
        if let Some(r) = self.sound {
            out.push((r, Target::Sounds));
        }
        for (i, r) in &self.sounds {
            out.push((*r, Target::AddSound(*i)));
        }
        if let Some(r) = self.shade {
            out.push((r, Target::Shade(0.0, 0.0)));
        }
        if let Some(r) = self.hue {
            out.push((r, Target::Hue(0.0)));
        }
        if let Some(r) = self.words {
            out.push((r, Target::Words));
        }
        for (look, r) in &self.looks {
            out.push((*r, Target::Look(*look)));
        }
        for (pace, r) in &self.paces {
            out.push((*r, Target::Pace(*pace)));
        }
        if let Some(r) = self.shuffle {
            out.push((r, Target::Shuffle));
        }
        if let Some(r) = self.scene_name {
            out.push((r, Target::SceneName));
        }
        // A faint one is a region too, so a press on it is refused rather than
        // falling to what lies under it; it takes no hover.
        if let Some(tools) = self.scene_tools {
            let targets = [
                Target::MoveScene(false),
                Target::MoveScene(true),
                Target::RemoveScene,
            ];
            out.extend(tools.into_iter().zip(targets));
        }
        out
    }
}

/// Where Studio puts everything, in logical px (the list scrolled).
#[derive(Clone, Debug, Default)]
pub struct StudioLayout {
    /// The canvas's room, as the sources are set: their stage while they are
    /// closed, over the list while it is open.
    pub area: Rect,
    /// The canvas's room closed and open, for the motion between them.
    pub areas: [Rect; 2],
    /// The list's glass, while it is open.
    pub list: Option<Rect>,
    /// The list's glass where it opens, laid out also while it is closed, so it can
    /// grow out of the handle and fold back into it.
    pub sheet: Rect,
    /// The handle the sources fold into: glass on the closed canvas's
    /// foot, half on it, carrying the scenes after its meter.
    pub button: Rect,
    /// The handle's glyph and meter: it opens the sources while they are closed.
    pub opener: Rect,
    /// The scenes: in the handle (0), and on the list's first line after the fold
    /// (1), so they are carried between the two as the glyph is.
    pub scenes: [Scenes; 2],
    /// The sources' glyph in the handle.
    pub glyph: Rect,
    /// The meter of what the clip hears, in the handle.
    pub meter: Rect,
    /// On the list's first line, its middle: the glyph, lit; it folds the list back.
    pub fold: Rect,
    /// Docked glass (Rail, Docks) rather than a floating lens.
    pub docked: bool,
    /// The part of the list its rows show through.
    pub view: Rect,
    /// The list's content height, unscrolled.
    pub content: f64,
    /// Whether the rows name their sources (a narrow list keeps the glyphs only).
    pub named: bool,
    /// The edited game's name: opens the games to choose from.
    pub chooser: Rect,
    /// The button to the game's video, beside its name.
    pub video: Option<Rect>,
    /// The button that offers the sources that can be added.
    pub plus: Option<Rect>,
    /// The picture sources, front first.
    pub rows: Vec<SourceRow>,
    /// The sounds: the game's on its picture's row, then the sources that are only
    /// sound, in clip order.
    pub strips: Vec<StripRow>,
    /// The lens beside the selected source on the canvas, while one is
    /// selected and not being dragged.
    pub lens: Option<Rect>,
    /// What the lens and its popovers keep clear of: the selected source
    /// as drawn, with its handles.
    pub around: Option<Rect>,
    /// The lens's swatch, for a color or text source: opens its picker.
    pub swatch: Option<Rect>,
    /// The lens's letters, for a text source: opens its words and looks.
    pub letters: Option<Rect>,
    /// What the selected source captures, on its lens.
    pub captures: Option<Rect>,
    /// The lens's pace, for a slideshow: opens its pace and order.
    pub slides: Option<Rect>,
    /// The lens's mask shapes.
    pub masks: Vec<(Shape, Rect)>,
    /// The lens's transform button: opens the selection's numbers.
    pub transform: Option<Rect>,
    /// The lens's opacity slider.
    pub slider: Option<Rect>,
    /// The lens's buttons: a layer forward, a layer back, remove.
    pub tools: Option<[Rect; 3]>,
    /// Which of them can act: one that cannot is drawn faint and takes no pointer.
    pub tools_live: [bool; 3],
    /// The open popover, over everything.
    pub popover: Option<PopoverLayout>,
    /// How near the balance's middle lands on it, px.
    snap: f64,
}

/// The scenes in one place: a segment for each that fits, as a run round
/// the one that shows, then the button that adds one while another can be.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Scenes {
    /// Each scene laid out, by its place in the profile, and its segment, in order.
    pub segments: Vec<(usize, Rect)>,
    /// The button that adds a scene.
    pub add: Option<Rect>,
}

impl Scenes {
    /// How wide the segments and the button are, with the gap between them.
    pub fn width(&self) -> f64 {
        let right = |r: &Rect| r.x + r.w;
        let first = self.segments.first().map(|(_, r)| r.x);
        let start = first.or(self.add.map(|r| r.x)).unwrap_or(0.0);
        let end = self
            .add
            .as_ref()
            .map(right)
            .or(self.segments.last().map(|(_, r)| right(r)))
            .unwrap_or(start);
        end - start
    }

    /// Moves them by `(dx, dy)`.
    pub fn offset(&mut self, dx: f64, dy: f64) {
        let by = |r: &mut Rect| {
            r.x += dx;
            r.y += dy;
        };
        self.segments.iter_mut().for_each(|(_, r)| by(r));
        self.add.iter_mut().for_each(by);
    }

    fn regions(&self) -> Vec<(Rect, Target)> {
        let mut out: Vec<(Rect, Target)> = self
            .segments
            .iter()
            .map(|(i, r)| (*r, Target::Scene(*i)))
            .collect();
        out.extend(self.add.map(|r| (r, Target::AddScene)));
        out
    }
}

/// A scene's segment width: a named one's token width, else a row for its number.
fn scene_width(scene: &glint_core::profiles::Scene, tokens: &Tokens) -> f64 {
    if scene.name.trim().is_empty() {
        tokens.layout.row
    } else {
        tokens.studio.scene
    }
}

/// The scenes from `(x, y)` within `room` px: the run round the one that shows that
/// fits, after room is kept for the add button while one can be added.
fn scene_strip(app: &App, x: f64, y: f64, room: f64, tokens: &Tokens) -> Scenes {
    let (t, s) = (&tokens.layout, &tokens.space);
    let profile = &app.studio.profile;
    let addable = profile.scenes.len() < glint_core::profiles::MAX_SCENES;
    let keep = if addable { s.xs + t.row } else { 0.0 };
    let widths: Vec<f64> = profile
        .scenes
        .iter()
        .map(|scene| scene_width(scene, tokens))
        .collect();
    let shown = profile.shown_index().unwrap_or(0);
    let mut at = x;
    let segments = scene_run(&widths, shown, room - keep)
        .map(|i| {
            let r = Rect::new(at, y, widths[i], t.row);
            at += widths[i];
            (i, r)
        })
        .collect::<Vec<_>>();
    let add = addable.then(|| {
        let gap = if segments.is_empty() { 0.0 } else { s.xs };
        Rect::new(at + gap, y, t.row, t.row)
    });
    Scenes { segments, add }
}

/// Of segments `widths` wide, the run that fits in `room` round the `shown` one,
/// grown a step after it, then a step before, in turn. The shown one is always in it.
pub fn scene_run(widths: &[f64], shown: usize, room: f64) -> std::ops::Range<usize> {
    let n = widths.len();
    if n == 0 {
        return 0..0;
    }
    let shown = shown.min(n - 1);
    let (mut a, mut b, mut used) = (shown, shown + 1, widths[shown]);
    loop {
        let mut grew = false;
        if b < n && used + widths[b] <= room {
            used += widths[b];
            b += 1;
            grew = true;
        }
        if a > 0 && used + widths[a - 1] <= room {
            a -= 1;
            used += widths[a];
            grew = true;
        }
        if !grew {
            return a..b;
        }
    }
}

impl StudioLayout {
    /// A field's place: Studio's fields are in its popovers.
    pub fn field(&self, field: Field) -> Option<Rect> {
        self.popover
            .as_ref()?
            .fields
            .iter()
            .find(|(f, _)| *f == field)
            .map(|(_, r)| *r)
    }

    /// What the keyboard's ring goes round for `target`, laid out at `r`, and its
    /// corners.
    pub(crate) fn ringed(&self, target: Target, r: Rect, tokens: &Tokens) -> (Rect, f64) {
        match &self.popover {
            Some(pop) => pop.ringed(target, r, tokens),
            None => (r, ring_round(target, tokens)),
        }
    }

    /// Whether the open popover lies over the lens, so a menu from its fields
    /// opens upward too, away from the source.
    pub fn rises(&self) -> bool {
        matches!((&self.popover, self.lens), (Some(p), Some(lens)) if p.rect.y + p.rect.h <= lens.y)
    }

    /// How far the list can scroll.
    pub fn max_scroll(&self) -> f64 {
        (self.content - self.view.h).max(0.0)
    }

    /// Where `x` is along the `index`th strip's axis, 0 to 1.
    pub fn fader_value(&self, index: usize, x: f64) -> f32 {
        let r = self
            .strips
            .iter()
            .find(|s| s.index == index)
            .map(|s| s.axis)
            .unwrap_or_default();
        ((x - r.x) / r.w.max(1.0)).clamp(0.0, 1.0) as f32
    }

    /// The balance under `x`, -1 to 1, in hundredths; the middle within the snapping
    /// distance.
    pub fn balance_value(&self, x: f64) -> f32 {
        let r = self
            .popover
            .as_ref()
            .and_then(|p| p.balance)
            .unwrap_or_default();
        let middle = r.x + r.w / 2.0;
        if (x - middle).abs() <= self.snap {
            return 0.0;
        }
        let v = ((x - middle) / (r.w / 2.0).max(1.0)).clamp(-1.0, 1.0);
        ((v * 100.0).round() / 100.0) as f32
    }

    /// The controls that take the pointer: the handle while the sources are closed,
    /// else the list's, cut to what shows of it; then the lens's over the canvas (a
    /// press on its glass does nothing). An open popover's are the view's, over all.
    pub fn regions(&self) -> Vec<(Rect, Target)> {
        let mut out = Vec::new();
        if self.list.is_some() {
            out.extend(self.list_regions());
        } else {
            out.push((self.button, Target::None));
            out.extend(self.handle());
        }
        if let Some(lens) = self.lens {
            out.push((lens, Target::None));
            out.extend(self.lens_targets());
        }
        out
    }

    /// The keyboard's order: the handle's glyph and scenes while
    /// the sources are closed, else the list's controls as they read, line by line
    /// and along each, whole where they are scrolled away; then the selected source
    /// on the canvas, and its lens's controls.
    pub fn order(&self) -> Vec<(Rect, Target)> {
        let mut out = if self.list.is_some() {
            reading(self.listed())
        } else {
            self.handle()
        };
        if let (Some(around), Some(_)) = (self.around, self.lens) {
            out.push((around, Target::Canvas));
        }
        out.extend(self.lens_targets());
        out
    }

    /// The closed handle's controls: its glyph and meter, which open the sources,
    /// then its scenes.
    fn handle(&self) -> Vec<(Rect, Target)> {
        let mut out = vec![(self.opener, Target::Shown(Panel::Sources))];
        out.extend(self.scenes[0].regions());
        out
    }

    /// The lens's controls, while it shows.
    fn lens_targets(&self) -> Vec<(Rect, Target)> {
        let mut out = Vec::new();
        if self.lens.is_none() {
            return out;
        }
        if let Some(r) = self.captures {
            out.push((r, Target::Captures));
        }
        if let Some(r) = self.swatch {
            out.push((r, Target::Swatch));
        }
        if let Some(r) = self.letters {
            out.push((r, Target::Letters));
        }
        if let Some(r) = self.slides {
            out.push((r, Target::Slides));
        }
        for (shape, r) in &self.masks {
            out.push((*r, Target::Mask(*shape)));
        }
        if let Some(slider) = self.slider {
            out.push((slider, Target::Opacity(0.0)));
        }
        if let Some(r) = self.transform {
            out.push((r, Target::Transform));
        }
        if let Some(tools) = self.tools {
            let targets = [
                Target::Reorder(true),
                Target::Reorder(false),
                Target::Remove,
            ];
            out.extend(tools.into_iter().zip(targets));
        }
        out
    }

    /// The open list's controls, cut to what shows of it.
    fn list_regions(&self) -> Vec<(Rect, Target)> {
        let v = self.view;
        self.listed()
            .into_iter()
            .filter_map(|(r, target)| {
                let (y0, y1) = (r.y.max(v.y), (r.y + r.h).min(v.y + v.h));
                (y1 > y0).then(|| (Rect::new(r.x, y0, r.w, y1 - y0), target))
            })
            .collect()
    }

    /// The open list's controls where they are laid out, scrolled, whole.
    pub(crate) fn listed(&self) -> Vec<(Rect, Target)> {
        let mut list = vec![
            (self.chooser, Target::Chooser),
            (self.fold, Target::Shown(Panel::Sources)),
        ];
        if let Some(r) = self.video {
            list.push((r, Target::Video));
        }
        if let Some(r) = self.plus {
            list.push((r, Target::Plus));
        }
        list.extend(self.scenes[1].regions());
        for row in &self.rows {
            list.push((row.row, Target::Source(row.index)));
            list.push((row.eye, Target::Eye(row.index)));
        }
        for strip in &self.strips {
            list.push((strip.axis, Target::Fader(strip.index, 0.0)));
            list.push((strip.mute, Target::StripMute(strip.index)));
            list.push((strip.settings, Target::Strip(strip.index)));
            for (k, r) in (1..=TRACKS).zip(strip.tracks) {
                if r.w > 0.0 {
                    list.push((r, Target::Route(strip.index, k)));
                }
            }
        }
        list
    }

    /// The slider's value under `x`, 0 to 1.
    pub fn slider_value(&self, x: f64) -> f32 {
        let r = self.slider.unwrap_or_default();
        ((x - r.x) / r.w.max(1.0)).clamp(0.0, 1.0) as f32
    }

    /// The saturation and value under `(x, y)` on the color picker's square, 0 to 1.
    pub fn shade_value(&self, x: f64, y: f64) -> (f32, f32) {
        let r = self
            .popover
            .as_ref()
            .and_then(|p| p.shade)
            .unwrap_or_default();
        let saturation = ((x - r.x) / r.w.max(1.0)).clamp(0.0, 1.0);
        let value = 1.0 - ((y - r.y) / r.h.max(1.0)).clamp(0.0, 1.0);
        (saturation as f32, value as f32)
    }

    /// The hue under `x` on the color picker's strip, in degrees.
    pub fn hue_value(&self, x: f64) -> f32 {
        let r = self
            .popover
            .as_ref()
            .and_then(|p| p.hue)
            .unwrap_or_default();
        (((x - r.x) / r.w.max(1.0)).clamp(0.0, 1.0) * 360.0) as f32
    }
}

/// `controls` as they read: line by line from the top, each line from
/// its start. A control is on a line when its middle is within the line's first.
fn reading(mut controls: Vec<(Rect, Target)>) -> Vec<(Rect, Target)> {
    let middle = |r: &Rect| r.y + r.h / 2.0;
    controls.sort_by(|a, b| middle(&a.0).total_cmp(&middle(&b.0)));
    let mut start = 0;
    while start < controls.len() {
        let first = controls[start].0;
        let line = controls[start..]
            .iter()
            .take_while(|c| middle(&c.0) <= first.y + first.h)
            .count()
            .max(1);
        controls[start..start + line].sort_by(|a, b| a.0.x.total_cmp(&b.0.x));
        start += line;
    }
    controls
}

/// The corner of the keyboard's ring round Studio's `target`: square
/// round the selected source, as its box is; a control's otherwise.
pub(crate) fn ring_round(target: Target, tokens: &Tokens) -> f64 {
    match target {
        Target::Canvas => 0.0,
        _ => tokens.shape.radius_sm,
    }
}

/// The keyboard's ring round `target` at `r`, as strong as
/// `alpha`, while the keyboard is on it: drawn with the control, so it comes, goes
/// and moves with what it is round.
fn ring(p: &mut Painter<'_>, app: &App, target: Target, r: Rect, alpha: f64) {
    if alpha <= 0.0 || !app.focus.is_some_and(|f| f.same(target)) {
        return;
    }
    let whole = p.alpha;
    p.alpha = whole * alpha;
    p.focus_ring(r, ring_round(target, p.tokens));
    p.alpha = whole;
}

/// The keyboard's ring round whichever of `controls` it is on; they are asked for
/// only while the keyboard is on one of Studio's controls.
fn ring_among(p: &mut Painter<'_>, app: &App, controls: impl FnOnce() -> Vec<(Rect, Target)>) {
    let Some(focus) = app.focus else {
        return;
    };
    if let Some((r, target)) = controls().into_iter().find(|(_, t)| t.same(focus)) {
        ring(p, app, target, r, 1.0);
    }
}

/// The keyboard's ring round `pop`'s control it is on, as that is drawn.
fn popover_ring(p: &mut Painter<'_>, app: &App, pop: &PopoverLayout) {
    let Some(focus) = app.focus else {
        return;
    };
    if let Some((r, target)) = pop.order().into_iter().find(|(_, t)| t.same(focus)) {
        let (shape, radius) = pop.ringed(target, r, p.tokens);
        p.focus_ring(shape, radius);
    }
}

/// Where a popover's switch is drawn on its line `r`: at its start.
fn switch_place(r: Rect, tokens: &Tokens) -> Rect {
    Rect::new(r.x, r.y, tokens.layout.switch[0], r.h)
}

/// The kinds of source that can be added, in the order offered.
const ADDS: [Kind; 10] = [
    Kind::Image,
    Kind::Slideshow,
    Kind::Video,
    Kind::Text,
    Kind::Color,
    Kind::Window,
    Kind::Display,
    Kind::Device,
    Kind::Webcam,
    Kind::Game,
];

/// Studio in the window's `content`, for the arrangement chosen, with its
/// sources open or closed. Both places are laid out, so the motion between
/// them only draws. The lens waits for the canvas: see [`lens`].
pub fn layout(app: &App, content: Rect, tokens: &Tokens) -> StudioLayout {
    let (t, s) = (&tokens.layout, &tokens.space);
    let c = content;
    let window = &app.config.window;
    let docked = window.arrangement != Arrangement::Island;
    let mut l = StudioLayout {
        docked,
        snap: t.snap,
        ..StudioLayout::default()
    };
    // Closed: the canvas on its stage, the content's share, centered, with room
    // under it for the handle's lower half. The canvas is fitted here, so the
    // handle can sit on its foot.
    let share = tokens.studio.stage;
    let below = t.row / 2.0 + s.sm;
    let (w, h) = (
        (c.w * share).max(1.0),
        (c.h * share).min(c.h - 2.0 * below).max(1.0),
    );
    let stage = Rect::new(c.x + (c.w - w) / 2.0, c.y + (c.h - h) / 2.0, w, h);
    let (closed, _) = crate::view::fit(stage, app.studio.frame());
    // The handle: centered on the canvas's foot, half on it, a row tall. Its glyph
    // at its start; the meter after it, kept off the scenes, which follow as far as
    // the canvas is wide.
    let foot = closed.y + closed.h;
    let opener = tokens.studio.handle;
    let mut strip = scene_strip(app, 0.0, 0.0, closed.w - opener, tokens);
    let width = opener + strip.width();
    l.button = Rect::new(
        closed.x + (closed.w - width) / 2.0,
        foot - t.row / 2.0,
        width,
        t.row,
    );
    let b = l.button;
    l.opener = Rect::new(b.x, b.y, opener, t.row);
    strip.offset(b.x + opener, b.y);
    l.scenes[0] = strip;
    l.glyph = Rect::new(b.x, b.y, t.row, t.row);
    let h = 2.0 * t.meter + t.hairline;
    let from = l.glyph.x + t.row + s.xs;
    l.meter = Rect::new(
        from,
        b.y + (b.h - h) / 2.0,
        (l.opener.x + l.opener.w - s.md - from).max(1.0),
        h,
    );
    // Open: the canvas's room, the window's gutter in from the content's edges (and
    // from the docks' bar), over the list.
    let top = if window.arrangement == Arrangement::Docks {
        c.y + t.gutter
    } else {
        c.y
    };
    let room = Rect::new(
        c.x + t.gutter,
        top,
        (c.w - 2.0 * t.gutter).max(1.0),
        (c.y + c.h - t.gutter - top).max(1.0),
    );
    // The canvas keeps the window's gutter from the list, as every panel keeps it
    // from the window's edges, so the list's glass reads the room's light rather
    // than the picture's edge.
    let apart = t.gutter;
    let list = if docked {
        let w = (c.w - 2.0 * s.xs).max(0.0);
        let h = list_height(app, tokens, w).min(c.h / 2.0);
        Rect::new(c.x + s.xs, c.y + c.h - s.xs - h, w, h)
    } else {
        let foot = room.y + room.h;
        let h = list_height(app, tokens, room.w).min(room.h / 2.0);
        let (fw, fh) = app.studio.frame();
        let aspect = f64::from(fw.max(1)) / f64::from(fh.max(1));
        let canvas = room.w.min((foot - h - apart - room.y).max(1.0) * aspect);
        // As wide as the canvas, so the two line up; wider where a row needs it.
        let w = canvas.max(one_line(tokens) + 2.0 * t.inset).min(room.w);
        Rect::new(room.x + (room.w - w) / 2.0, foot - h, w, h)
    };
    let open = Rect::new(room.x, room.y, room.w, (list.y - apart - room.y).max(1.0));
    l.areas = [closed, open];
    let shown = window.shows(Panel::Sources);
    l.area = if shown { open } else { closed };
    l.sheet = list;
    l.list = shown.then_some(list);
    // Its content keeps the panel's inset from its edges.
    let inset = t.inset;
    l.view = Rect::new(
        list.x,
        list.y + inset,
        list.w,
        (list.h - 2.0 * inset).max(0.0),
    );
    let start = list.y + inset;
    let end = list_content(
        &mut l,
        app,
        tokens,
        list.x + inset,
        list.w - 2.0 * inset,
        start,
    );
    l.content = end - start;
    let scroll = app.studio_scroll.clamp(0.0, l.max_scroll());
    shift(&mut l, -scroll);
    l.popover = popover(app, &l, c, tokens);
    l
}

/// The list's height, its glass `w` wide: its content and its padding.
fn list_height(app: &App, tokens: &Tokens, w: f64) -> f64 {
    let inset = tokens.layout.inset;
    let inside = (w - 2.0 * inset).max(0.0);
    let mut scratch = StudioLayout::default();
    list_content(&mut scratch, app, tokens, 0.0, inside, 0.0) + 2.0 * inset
}

/// The lens beside `around`, the selected source on screen with its handles:
/// under it where it fits on the `canvas`, else over it; where
/// the canvas has no room, under or over it in the `window`'s room; only where neither
/// has, inside its foot. Centered on the source, kept over the canvas's span while it
/// is as wide, a panel's inset in from the canvas's edges and the room's, and, while
/// the sources are closed, over their handle. In one line: a color or text
/// source's swatch and a text's letters, the mask shapes, the opacity, a
/// layer forward and back, and remove.
pub fn lens(
    l: &mut StudioLayout,
    around: Rect,
    (canvas, window): (Rect, Rect),
    tokens: &Tokens,
    kind: Option<Kind>,
) {
    let (t, s) = (&tokens.layout, &tokens.space);
    // The kind's own buttons lead: what it captures, a color's swatch, a text's
    // letters, a slideshow's pace.
    let swatch = matches!(kind, Some(Kind::Color | Kind::Text));
    let letters = kind == Some(Kind::Text);
    let pace = kind == Some(Kind::Slideshow);
    let captures = kind.is_some_and(crate::studio::chooses);
    let leading =
        usize::from(captures) + usize::from(swatch) + usize::from(letters) + usize::from(pace);
    let lead = if leading == 0 {
        0.0
    } else {
        leading as f64 * (t.row + s.xs) - s.xs + s.md
    };
    let shapes = SHAPES.len() as f64 * (t.row + s.xs) - s.xs;
    // The opacity's glyph, then its slider.
    let opacity = t.row + 2.0 * label_column(tokens);
    // The transform's button sits between the opacity and the order.
    let inside = lead + shapes + s.md + opacity + s.md + t.row + s.md + 2.0 * t.row + s.md + t.row;
    let (w, h) = (inside + 2.0 * s.sm, t.row + 2.0 * s.xs);
    let edge = t.inset;
    let foot = |room: Rect| {
        let foot = room.y + room.h - edge;
        if l.list.is_none() {
            foot.min(l.button.y - s.sm)
        } else {
            foot
        }
    };
    let (below, above) = (around.y + around.h + s.sm, around.y - s.sm - h);
    let fits =
        |room: Rect, y: f64| w + 2.0 * edge <= room.w && y >= room.y + edge && y + h <= foot(room);
    let spot = [
        (canvas, below),
        (canvas, above),
        (window, below),
        (window, above),
    ]
    .into_iter()
    .find(|&(room, y)| fits(room, y));
    let (room, y) = spot.unwrap_or_else(|| {
        let top = window.y + edge;
        let y = (around.y + around.h - s.sm - h).clamp(top, (foot(window) - h).max(top));
        (window, y)
    });
    // Across: centered on the source, over the canvas's span while it is as wide
    // (else centered on the canvas), then within its room.
    let within = |r: Rect, x: f64| {
        let (left, right) = (r.x + edge, r.x + r.w - edge - w);
        if right >= left {
            x.clamp(left, right)
        } else {
            r.x + (r.w - w) / 2.0
        }
    };
    let x = within(room, within(canvas, around.x + around.w / 2.0 - w / 2.0));
    l.lens = Some(Rect::new(x, y, w, h));
    l.around = Some(around);
    let (mut x, y) = (x + s.sm, y + s.xs);
    let mut slots = (0..leading).map(|i| Rect::new(x + i as f64 * (t.row + s.xs), y, t.row, t.row));
    if captures {
        l.captures = slots.next();
    }
    if swatch {
        l.swatch = slots.next();
    }
    if letters {
        l.letters = slots.next();
    }
    if pace {
        l.slides = slots.next();
    }
    x += lead;
    for (j, shape) in SHAPES.iter().enumerate() {
        l.masks.push((
            *shape,
            Rect::new(x + j as f64 * (t.row + s.xs), y, t.row, t.row),
        ));
    }
    x += shapes + s.md;
    // Inset by the knob's half width, so the knob stays inside at either end.
    l.slider = Some(Rect::new(
        x + t.row + t.handle,
        y,
        (opacity - t.row - 2.0 * t.handle).max(1.0),
        t.row,
    ));
    x += opacity + s.md;
    l.transform = Some(Rect::new(x, y, t.row, t.row));
    x += t.row + s.md;
    l.tools = Some([
        Rect::new(x, y, t.row, t.row),
        Rect::new(x + t.row, y, t.row, t.row),
        Rect::new(x + 2.0 * t.row + s.md, y, t.row, t.row),
    ]);
}

/// The open popover, under the button it opened from or over it, inside
/// `room`; its content's edge meets the button's (the start's for a button at a
/// line's start). `None` while nothing is open, or while its button does not show.
pub fn popover(app: &App, l: &StudioLayout, room: Rect, tokens: &Tokens) -> Option<PopoverLayout> {
    let (t, s) = (&tokens.layout, &tokens.space);
    let open = app.popover.as_ref()?;
    // The color picker and the words are the lens's, which shows with the list
    // closed too; a scene's is its segment's, in the handle or on the list.
    if !matches!(
        open,
        Popover::Color { .. }
            | Popover::Words
            | Popover::Slides
            | Popover::Captures
            | Popover::Scene
            | Popover::Transform
    ) {
        l.list?;
    }
    let (button, start) = match open {
        Popover::Color { .. } => (l.swatch?, true),
        Popover::Words => (l.letters?, true),
        Popover::Slides => (l.slides?, true),
        Popover::Captures => (l.captures?, true),
        Popover::Transform => (l.transform?, false),
        Popover::Games => (l.chooser, true),
        Popover::Video => (l.video?, true),
        Popover::Scene => (shown_segment(app, l)?, true),
        Popover::Add
        | Popover::Windows
        | Popover::Devices
        | Popover::Displays
        | Popover::Sounds => (l.plus?, false),
        Popover::Strip(_) => {
            let (index, ..) = app.selected_strip()?;
            (l.strips.iter().find(|r| r.index == index)?.settings, false)
        }
    };
    let iw = t.side_panel - 2.0 * s.md;
    // A column of games is as tall as the room lets it be.
    let column = ((room.h - 2.0 * (s.sm + s.md) + s.xs) / (t.row + s.xs))
        .floor()
        .max(1.0) as usize;
    // Returns how wide and where it ends.
    let fill = |p: &mut PopoverLayout, x: f64, y: f64| match open {
        Popover::Games => picks(
            &mut p.games,
            app.chooser().games.len(),
            tokens,
            x,
            iw,
            y,
            column,
        ),
        Popover::Add => {
            let w = t.row + 2.0 * label_column(tokens);
            (w, adds(p, app, tokens, x, w, y))
        }
        Popover::Windows => {
            let n = app.studio.addable_windows().len();
            picks(&mut p.windows, n, tokens, x, iw, y, column)
        }
        Popover::Devices => {
            let n = app.studio.addable_devices().len();
            picks(&mut p.devices, n, tokens, x, iw, y, column)
        }
        Popover::Displays => {
            let n = app.studio.addable_displays().len();
            picks(&mut p.displays, n, tokens, x, iw, y, column)
        }
        Popover::Sounds => {
            let n = app.addable_sounds().len();
            picks(&mut p.sounds, n, tokens, x, iw, y, column)
        }
        Popover::Captures => {
            let n = app.studio.captures(&app.config.webcam).len();
            let (w, y) = picks(&mut p.captures, n, tokens, x, iw, y, column);
            if app.studio.selected_kind() == Some(Kind::Webcam) {
                (w, separate(p, tokens, x, w, y + s.md))
            } else {
                (w, y)
            }
        }
        Popover::Color { .. } => (iw, picker(p, tokens, x, iw, y)),
        Popover::Words => (iw, words(p, tokens, x, iw, y)),
        Popover::Slides => (iw, slides(p, tokens, x, iw, y)),
        Popover::Video => (iw, output(p, tokens, x, iw, y)),
        Popover::Strip(_) => (iw, strip_settings(p, app, tokens, x, iw, y)),
        Popover::Scene => {
            p.scene_tools_live = scene_tools_live(app);
            scene_tools(p, tokens, x, y)
        }
        Popover::Transform => (iw, transform(p, app, tokens, x, iw, y)),
    };
    let (w, end) = fill(&mut PopoverLayout::default(), 0.0, 0.0);
    let (w, h) = (w + 2.0 * s.md, end + 2.0 * s.md);
    let from_lens = matches!(
        open,
        Popover::Color { .. }
            | Popover::Words
            | Popover::Slides
            | Popover::Captures
            | Popover::Transform
    );
    let rect = match (l.lens, l.around) {
        (Some(lens), Some(around)) if from_lens => {
            off_source(button, (w, h), room, (lens, around), tokens, start)
        }
        _ => crate::widgets::popover_rect(button, w, h, room, tokens, start),
    };
    let mut p = PopoverLayout {
        rect,
        ..PopoverLayout::default()
    };
    fill(&mut p, rect.x + s.md, rect.y + s.md);
    Some(p)
}

/// A popover `w` by `h` opened from `button` on the `lens`, clear of the
/// source `around` it is for: on the lens's side away from the source, from its
/// button as any popover; where that side has no room, beside the source on the
/// other, as near the button as it can be (over the lens only in a window too short
/// for both); only where neither fits, where any popover goes
/// ([`crate::widgets::popover_rect`]), which may cover it.
fn off_source(
    button: Rect,
    (w, h): (f64, f64),
    room: Rect,
    (lens, around): (Rect, Rect),
    tokens: &Tokens,
    start: bool,
) -> Rect {
    let s = &tokens.space;
    let (top, foot) = (room.y + s.sm, room.y + room.h - s.sm);
    let (left, right) = (room.x + s.sm, room.x + room.w - s.sm - w);
    let clear = |r: &Rect| !r.meets(&around) && !r.meets(&lens);
    // The lens is under the source when its middle is lower than the source's.
    let under = lens.center().1 > around.center().1;
    let (away, toward) = if under {
        (lens.y + lens.h + s.xs, lens.y - s.xs - h)
    } else {
        (lens.y - s.xs - h, lens.y + lens.h + s.xs)
    };
    let at = if start {
        button.x - s.md
    } else {
        button.x + button.w + s.md - w
    };
    let away = Rect::new(at.clamp(left, right.max(left)), away, w, h);
    if away.y >= top && away.y + h <= foot && clear(&away) {
        return away;
    }
    let y = toward.clamp(top, (foot - h).max(top));
    let mut beside = [around.x - s.sm - w, around.x + around.w + s.sm];
    beside.sort_by(|a, b| (a - at).abs().total_cmp(&(b - at).abs()));
    let beside = beside
        .map(|x| Rect::new(x, y, w, h))
        .into_iter()
        .filter(|r| r.x >= left && r.x <= right);
    // Clear of both; else, in a window too short for that, of the source at
    // least: what is placed must show, and the lens waits under the popover.
    let mut spots = beside
        .clone()
        .filter(clear)
        .chain(beside.filter(|r| !r.meets(&around)));
    spots
        .next()
        .unwrap_or_else(|| crate::widgets::popover_rect(button, w, h, room, tokens, start))
}

/// The shown scene's segment where the scenes are now: on the list's first line
/// while it is open, else in the handle.
fn shown_segment(app: &App, l: &StudioLayout) -> Option<Rect> {
    let shown = app.studio.profile.shown_index()?;
    let place = &l.scenes[usize::from(l.list.is_some())];
    place
        .segments
        .iter()
        .find(|(i, _)| *i == shown)
        .map(|(_, r)| *r)
}

/// Which of the shown scene's buttons can act: earlier, later, remove (the last
/// scene stays).
pub(crate) fn scene_tools_live(app: &App) -> [bool; 3] {
    let profile = &app.studio.profile;
    let n = profile.scenes.len();
    let index = profile.shown_index().unwrap_or(0);
    [index > 0, index + 1 < n, n > 1]
}

/// Which of the lens's buttons can act on the selected source: a layer forward, a
/// layer back, remove.
pub fn tools_live(app: &App) -> [bool; 3] {
    let n = app.studio.profile.sources().len();
    let index = app.studio.selected.unwrap_or(0);
    [index + 1 < n, index > 0, true]
}

/// The shown scene's name, then its buttons to move it earlier and later in the
/// row, then remove, on one line from `y`. Returns how wide it is and
/// where it ends.
fn scene_tools(p: &mut PopoverLayout, tokens: &Tokens, x: f64, y: f64) -> (f64, f64) {
    let (t, s) = (&tokens.layout, &tokens.space);
    let name = 2.0 * label_column(tokens);
    p.scene_name = Some(Rect::new(x, y, name, t.row));
    let at = x + name + s.sm;
    p.scene_tools = Some([
        Rect::new(at, y, t.row, t.row),
        Rect::new(at + t.row, y, t.row, t.row),
        Rect::new(at + 2.0 * t.row + s.md, y, t.row, t.row),
    ]);
    (name + s.sm + 3.0 * t.row + s.md, y + t.row)
}

/// A slideshow's paces from `y`, `iw` wide, as segments beside their name, then its
/// shuffle switch beside its. Returns where they end.
fn slides(p: &mut PopoverLayout, tokens: &Tokens, x: f64, iw: f64, y: f64) -> f64 {
    let (t, s) = (&tokens.layout, &tokens.space);
    let lx = x + label_column(tokens);
    let room = (x + iw - lx).max(0.0);
    p.labels
        .push((strings::SLIDES_INTERVAL, (x, y + t.row / 2.0)));
    let each = room / crate::studio::PACES.len() as f64;
    for (i, pace) in crate::studio::PACES.iter().enumerate() {
        p.paces
            .push((*pace, Rect::new(lx + i as f64 * each, y, each, t.row)));
    }
    let y = y + t.row + s.sm;
    p.labels
        .push((strings::SLIDES_SHUFFLE, (x, y + t.row / 2.0)));
    p.shuffle = Some(Rect::new(lx, y, room, t.row));
    y + t.row
}

/// The camera's switch for a video of its own, from `y`, `iw` wide. Returns where it
/// ends.
fn separate(p: &mut PopoverLayout, tokens: &Tokens, x: f64, iw: f64, y: f64) -> f64 {
    let t = &tokens.layout;
    // Its name starts where the cameras' names do.
    let inset = tokens.space.md;
    p.labels
        .push((strings::SEPARATE_FILE, (x + inset, y + t.row / 2.0)));
    let [track, _] = t.switch;
    let w = track + inset;
    let name = Rect::new(x, y, (iw - w).max(0.0), t.row);
    p.abouts.push((name, crate::about::About::SeparateFile));
    p.separate = Some(Rect::new(x + iw - w, y, w, t.row));
    y + t.row
}

/// The selected source's transform from `y`, `iw` wide: its box's place
/// and size as numbers, its turn, its mirrors, its bounds and, while it has a box,
/// where its picture is held in it; then its lock. Returns where it ends.
fn transform(p: &mut PopoverLayout, app: &App, tokens: &Tokens, x: f64, iw: f64, y: f64) -> f64 {
    let (t, s) = (&tokens.layout, &tokens.space);
    let lx = x + label_column(tokens);
    let room = (x + iw - lx).max(0.0);
    let half = ((room - s.xs) / 2.0).max(0.0);
    let mut y = y;
    // Two numbers to a row: a place, then a size.
    for (label, pair) in [
        (strings::POSITION, [Field::Left, Field::Top]),
        (strings::SIZE, [Field::Width, Field::Tall]),
    ] {
        p.labels.push((label, (x, y + t.row / 2.0)));
        for (j, field) in pair.into_iter().enumerate() {
            let at = lx + j as f64 * (half + s.xs);
            p.fields.push((field, Rect::new(at, y, half, t.row)));
        }
        y += t.row + s.sm;
    }
    p.labels.push((strings::TURN, (x, y + t.row / 2.0)));
    p.fields.push((Field::Turn, Rect::new(lx, y, room, t.row)));
    y += t.row + s.sm;
    p.labels.push((strings::MIRROR, (x, y + t.row / 2.0)));
    for (j, across) in [true, false].into_iter().enumerate() {
        let at = lx + j as f64 * (t.row + s.xs);
        p.mirrors.push((across, Rect::new(at, y, t.row, t.row)));
    }
    y += t.row + s.sm;
    p.labels.push((strings::BOUNDS, (x, y + t.row / 2.0)));
    p.abouts
        .push((named(x, y, tokens), crate::about::About::Bounds));
    p.fields
        .push((Field::Bounds, Rect::new(lx, y, room, t.row)));
    y += t.row + s.sm;
    let boxed = app
        .studio
        .selected
        .and_then(|i| app.studio.profile.sources().get(i))
        .is_some_and(|s| s.transform.bounds != glint_core::scene::Bounds::None);
    if boxed {
        // The nine places as the box's own corners, edges and middle.
        p.labels.push((strings::ALIGN, (x, y + t.row / 2.0)));
        for align in glint_core::scene::Anchor::ALL {
            let (h, v) = align.sides();
            let at = (lx + f64::from(h + 1) * t.row, y + f64::from(v + 1) * t.row);
            p.aligns.push((align, Rect::new(at.0, at.1, t.row, t.row)));
        }
        y += 3.0 * t.row + s.sm;
    }
    p.labels.push((strings::LOCK, (x, y + t.row / 2.0)));
    p.lock = Some(Rect::new(lx, y, room, t.row));
    y + t.row
}

/// A text source's words from `y`, `iw` wide, then a switch for each look under
/// its one-word name. Returns where they end.
fn words(p: &mut PopoverLayout, tokens: &Tokens, x: f64, iw: f64, y: f64) -> f64 {
    let (t, s) = (&tokens.layout, &tokens.space);
    p.words = Some(Rect::new(x, y, iw, t.row));
    let mut y = y + t.row + s.md;
    let lx = x + label_column(tokens);
    for (look, name) in crate::studio::LOOKS.iter().zip([
        strings::TEXT_BOLD,
        strings::TEXT_OUTLINE,
        strings::TEXT_SHADOW,
    ]) {
        p.labels.push((name, (x, y + t.row / 2.0)));
        p.looks
            .push((*look, Rect::new(lx, y, (x + iw - lx).max(0.0), t.row)));
        y += t.row + s.sm;
    }
    y - s.sm
}

/// The color picker from `y`, `iw` wide: the square of saturation and value (square,
/// as the two weigh the same), then the hue's strip. Returns where it ends.
fn picker(p: &mut PopoverLayout, tokens: &Tokens, x: f64, iw: f64, y: f64) -> f64 {
    let (t, s) = (&tokens.layout, &tokens.space);
    p.shade = Some(Rect::new(x, y, iw, iw));
    let y = y + iw + s.sm;
    p.hue = Some(Rect::new(x, y, iw, t.row));
    y + t.row
}

/// `n` rows to pick from (the games to edit, the apps whose window can be added, or
/// the devices) from `y`, in columns of at most `column`, each `iw` wide. Returns
/// how wide they are and where they end.
fn picks(
    rows: &mut Vec<(usize, Rect)>,
    n: usize,
    tokens: &Tokens,
    x: f64,
    iw: f64,
    y: f64,
    column: usize,
) -> (f64, f64) {
    let (t, s) = (&tokens.layout, &tokens.space);
    for i in 0..n {
        let (col, row) = ((i / column) as f64, (i % column) as f64);
        rows.push((
            i,
            Rect::new(x + col * (iw + s.md), y + row * (t.row + s.xs), iw, t.row),
        ));
    }
    let columns = n.div_ceil(column).max(1) as f64;
    let rows = n.min(column) as f64;
    (
        columns * (iw + s.md) - s.md,
        y + (rows * (t.row + s.xs) - s.xs).max(0.0),
    )
}

/// The kinds of source that can be added, from `y`, each a row `w` wide: an image
/// always, a display while one is not shown, the game and the camera while they
/// are not there. Returns where they end.
fn adds(p: &mut PopoverLayout, app: &App, tokens: &Tokens, x: f64, w: f64, y: f64) -> f64 {
    let (t, s) = (&tokens.layout, &tokens.space);
    let mut y = y;
    for kind in ADDS.into_iter().filter(|k| match k {
        Kind::Image | Kind::Slideshow | Kind::Video | Kind::Color | Kind::Text => true,
        Kind::Display => !app.studio.addable_displays().is_empty(),
        Kind::Window => !app.studio.addable_windows().is_empty(),
        Kind::Device => !app.studio.addable_devices().is_empty(),
        _ => !app.studio.has(*k),
    }) {
        p.adds.push((kind, Rect::new(x, y, w, t.row)));
        y += t.row + s.xs;
    }
    // An app's sound is not a picture: it ends the list, and records to a track.
    if !app.addable_sounds().is_empty() {
        p.sound = Some(Rect::new(x, y, w, t.row));
        y += t.row + s.xs;
    }
    y - s.xs
}

/// How a row is laid out `w` wide. In one line, from the left: the glyph, the name,
/// the eye's place, then the decibel axis (the meter and the fader in one), mute,
/// the settings and the clip's tracks in use. The gain shows in decibels only while
/// the fader is dragged. Narrower, the names go (the glyphs stay);
/// narrower still, a sound's settings and tracks go to a second line. The axis keeps
/// at least four rows' width.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Plan {
    named: bool,
    two_lines: bool,
}

/// What a row needs, px: everything always there (the glyph, the eye's place, a
/// gap, the knob's room at both ends of the axis, a gap, mute); the settings and
/// the `n` tracks in use; a name. The gain's text takes no room: it shows only
/// while the fader is dragged, over it.
fn needs(tokens: &Tokens, n: u8) -> (f64, f64, f64) {
    let (t, s) = (&tokens.layout, &tokens.space);
    let base = 2.0 * t.row + s.md + 2.0 * t.handle + s.sm + t.row;
    let tracks = t.row + s.md + tracks_width(tokens, n);
    let name = 2.0 * label_column(tokens);
    (base, tracks, name)
}

/// The narrowest a row keeps everything on one line, with every track in use.
fn one_line(tokens: &Tokens) -> f64 {
    let (base, tracks, name) = needs(tokens, TRACKS);
    base + tracks + name + 4.0 * tokens.layout.row
}

fn plan(tokens: &Tokens, w: f64, n: u8) -> Plan {
    let (base, tracks, name) = needs(tokens, n);
    let fits = |extra: f64| w - base - extra >= 4.0 * tokens.layout.row;
    if fits(tracks + name) || fits(tracks) {
        Plan {
            named: fits(tracks + name),
            two_lines: false,
        }
    } else {
        Plan {
            named: fits(name),
            two_lines: true,
        }
    }
}

/// `n` track buttons side by side.
fn tracks_width(tokens: &Tokens, n: u8) -> f64 {
    let (t, s) = (&tokens.layout, &tokens.space);
    (f64::from(n) * (t.chip + s.xs) - s.xs).max(0.0)
}

/// The clip's tracks in use, as a bit for each (bit `k - 1` for track `k`): those
/// any sound is in, and the first, which holds the mix, always. The
/// mixer's rows show only these; a strip's settings show all six.
pub(crate) fn in_use(app: &App) -> u8 {
    let mut bits = 1u8;
    for (_, strip) in app.strips() {
        for k in 1..=TRACKS {
            if strip.routes(k) {
                bits |= 1 << (k - 1);
            }
        }
    }
    bits
}

/// The list's content from `y`, `w` wide: the game's line, then the picture
/// sources front first (the game's carrying its sound), then the sources that are
/// only sound. Returns where it ends.
fn list_content(l: &mut StudioLayout, app: &App, tokens: &Tokens, x: f64, w: f64, y: f64) -> f64 {
    let (t, s) = (&tokens.layout, &tokens.space);
    let used = in_use(app);
    let plan = plan(tokens, w, used.count_ones() as u8);
    l.named = plan.named;
    // The game's name, the button to its video beside it; adding at the line's end.
    // With the names shown, the video button stands over the rows' eyes and adding
    // over the last track, so the line's buttons sit on the columns under them.
    let room = (w - 2.0 * (t.row + s.xs)).max(0.0);
    let chooser = if plan.named {
        (t.row + 2.0 * label_column(tokens) - s.xs).min(room)
    } else {
        (t.row + 2.0 * label_column(tokens)).min(room)
    };
    l.chooser = Rect::new(x, y, chooser, t.row);
    l.video = Some(Rect::new(x + chooser + s.xs, y, t.row, t.row));
    let last = x + w - t.chip / 2.0;
    l.plus = Some(Rect::new(last - t.row / 2.0, y, t.row, t.row));
    // The glyph that folds the list back and the scenes after it, at the line's
    // middle, clear of the buttons at its ends.
    let after = x + chooser + s.xs + t.row + s.xs;
    let end = x + w - t.row - s.xs;
    let mut strip = scene_strip(app, 0.0, 0.0, end - after - t.row - s.xs, tokens);
    let group = t.row + s.xs + strip.width();
    let gx = (x + (w - group) / 2.0).clamp(after, (end - group).max(after));
    l.fold = Rect::new(gx, y, t.row, t.row);
    strip.offset(gx + t.row + s.xs, y);
    l.scenes[1] = strip;
    let mut y = y + t.row + s.sm;
    let gap = if plan.two_lines { s.sm } else { s.xs };
    let named = if plan.named {
        2.0 * label_column(tokens)
    } else {
        0.0
    };
    // The glyph and the name, then the eye.
    let picture = t.row + named + t.row;
    let strips = app.strips();
    let game = strips
        .iter()
        .position(|(source, _)| *source == Source::Game);
    let mut carried = None;
    let sources = &app.studio.profile.sources();
    let mut any = false;
    for index in (0..sources.len()).rev() {
        any = true;
        l.rows.push(SourceRow {
            index,
            row: Rect::new(x, y, picture, t.row),
            eye: Rect::new(x + picture - t.row, y, t.row, t.row),
        });
        // The front-most game carries the game's sound.
        let sound = (sources[index].kind == Kind::Game && carried.is_none())
            .then_some(game)
            .flatten();
        let h = match sound {
            Some(k) => {
                carried = Some(k);
                strip_row(l, tokens, plan, used, k, (x, w), picture, y, None)
            }
            None => t.row,
        };
        y += h + gap;
    }
    for k in (0..strips.len()).filter(|k| Some(*k) != carried) {
        any = true;
        let name = Rect::new(x, y, picture - t.row, t.row);
        y += strip_row(l, tokens, plan, used, k, (x, w), picture, y, Some(name)) + gap;
    }
    if any { y - gap } else { y - s.sm }
}

/// A sound's controls on its row at `y`, after the picture's `picture` px, for the
/// `k`th strip. Returns the row's height.
#[expect(
    clippy::too_many_arguments,
    reason = "one strip's place and what it holds"
)]
fn strip_row(
    l: &mut StudioLayout,
    tokens: &Tokens,
    plan: Plan,
    used: u8,
    k: usize,
    (x, w): (f64, f64),
    picture: f64,
    y: f64,
    name: Option<Rect>,
) -> f64 {
    let (t, s) = (&tokens.layout, &tokens.space);
    let (under, height) = if plan.two_lines {
        (y + t.row + s.xs, 2.0 * t.row + s.xs)
    } else {
        (y, t.row)
    };
    let tracks_w = tracks_width(tokens, used.count_ones() as u8);
    let left = x + w - tracks_w;
    // Only the tracks in use have a place; the others none.
    let mut tracks = [Rect::default(); TRACKS as usize];
    let mut j = 0.0;
    for (i, track) in tracks.iter_mut().enumerate() {
        if used & (1 << i) == 0 {
            continue;
        }
        *track = Rect::new(
            left + j * (t.chip + s.xs),
            under + (t.row - t.chip) / 2.0,
            t.chip,
            t.chip,
        );
        j += 1.0;
    }
    // The settings just before the tracks, on their line; mute before the settings,
    // or at the first line's end when they wrap.
    let settings = Rect::new(left - s.md - t.row, under, t.row, t.row);
    let mute_x = if plan.two_lines {
        x + w - t.row
    } else {
        settings.x - t.row
    };
    let mute = Rect::new(mute_x, y, t.row, t.row);
    // The gain's text takes no room of its own.
    let right = mute.x - s.sm;
    let start = x + picture + s.md;
    let axis = Rect::new(
        start + t.handle,
        y,
        (right - t.handle - start - t.handle).max(1.0),
        t.row,
    );
    l.strips.push(StripRow {
        index: k,
        row: Rect::new(x, y, w, height),
        name,
        axis,
        mute,
        settings,
        tracks,
    });
    height
}

fn shift(l: &mut StudioLayout, dy: f64) {
    let up = |r: &mut Rect| r.y += dy;
    up(&mut l.chooser);
    up(&mut l.fold);
    l.scenes[1].offset(0.0, dy);
    for r in [l.video.as_mut(), l.plus.as_mut()].into_iter().flatten() {
        up(r);
    }
    for row in &mut l.rows {
        up(&mut row.row);
        up(&mut row.eye);
    }
    for strip in &mut l.strips {
        up(&mut strip.row);
        up(&mut strip.axis);
        up(&mut strip.mute);
        up(&mut strip.settings);
        if let Some(r) = strip.name.as_mut() {
            up(r);
        }
        strip.tracks.iter_mut().for_each(up);
    }
}

/// A strip's settings from `y`: (for a game) whether it follows every game's mixer
/// or is this game's own, then mono, balance and delay. Returns where it ends.
fn strip_settings(
    l: &mut PopoverLayout,
    app: &App,
    tokens: &Tokens,
    x: f64,
    iw: f64,
    y: f64,
) -> f64 {
    let t = &tokens.layout;
    let s = &tokens.space;
    let lx = x + label_column(tokens);
    let w = (x + iw - lx).max(0.0);
    let mut y = y;
    if app.can_own() {
        let half = iw / 2.0;
        l.links.push((false, Rect::new(x, y, half, t.row)));
        l.links.push((true, Rect::new(x + half, y, half, t.row)));
        y += t.row + s.md;
    }
    if app.asks_desktop_sound() {
        l.labels
            .push((strings::DESKTOP_SOUND, (x, y + t.row / 2.0)));
        l.abouts
            .push((named(x, y, tokens), crate::about::About::DesktopSound));
        l.desktop = Some(Rect::new(lx, y, w, t.row));
        y += t.row + s.sm;
    }
    l.labels.push((strings::MONO, (x, y + t.row / 2.0)));
    l.abouts
        .push((named(x, y, tokens), crate::about::About::Mono));
    l.mono = Some(Rect::new(lx, y, w, t.row));
    y += t.row + s.sm;
    l.labels.push((strings::BALANCE, (x, y + t.row / 2.0)));
    // Inset like the opacity slider, so the knob stays inside.
    l.balance = Some(Rect::new(
        lx + t.handle,
        y,
        (w - 2.0 * t.handle).max(1.0),
        t.row,
    ));
    y += t.row + s.sm;
    l.labels.push((strings::DELAY, (x, y + t.row / 2.0)));
    l.abouts
        .push((named(x, y, tokens), crate::about::About::Delay));
    l.fields.push((Field::Delay, Rect::new(lx, y, w, t.row)));
    y += t.row + s.sm;
    // Every track, where one not yet in use is put in use.
    if let Some((i, ..)) = app.selected_strip() {
        l.labels.push((strings::TRACKS, (x, y + t.row / 2.0)));
        l.abouts
            .push((named(x, y, tokens), crate::about::About::Tracks));
        for k in 1..=TRACKS {
            let r = Rect::new(
                lx + f64::from(k - 1) * (t.chip + s.xs),
                y + (t.row - t.chip) / 2.0,
                t.chip,
                t.chip,
            );
            l.routes.push((i, k, r));
        }
        y += t.row + s.sm;
    }
    y - s.sm
}

/// A group's label column: wide enough for its longest one-word label.
fn label_column(tokens: &Tokens) -> f64 {
    tokens.layout.row * 2.0
}

/// The label at `(x, y)`'s place in its column, a row tall.
fn named(x: f64, y: f64, tokens: &Tokens) -> Rect {
    Rect::new(x, y, label_column(tokens), tokens.layout.row)
}

/// The game's size and rate, then the live preview's, from `y`. Returns where it
/// ends.
fn output(l: &mut PopoverLayout, tokens: &Tokens, x: f64, iw: f64, y: f64) -> f64 {
    let t = &tokens.layout;
    let s = &tokens.space;
    let lx = x + label_column(tokens);
    let w = (x + iw - lx).max(0.0);
    let mut y = y;
    // The game's own size and rate: fields with menus, as on System's
    // Video page; 0 follows System's.
    for (label, field) in [
        (strings::SIZE, Field::OutputHeight),
        (strings::FPS, Field::OutputFps),
    ] {
        l.labels.push((label, (x, y + t.row / 2.0)));
        l.cold.push(Rect::new(lx - t.row, y, t.row, t.row));
        l.fields.push((field, Rect::new(lx, y, w, t.row)));
        y += t.row + s.sm;
    }
    // The preview is not the output: no cold glyph, and its own row, a segmented
    // control.
    l.labels.push((strings::PREVIEW, (x, y + t.row / 2.0)));
    let part = w / PREVIEWS.len() as f64;
    for j in 0..PREVIEWS.len() {
        l.previews
            .push((j, Rect::new(lx + j as f64 * part, y, part, t.row)));
    }
    y + t.row
}

/// Draws the sources, open, closed or between; the lens over the canvas,
/// which carries the selection's glint pass, moved by `carried` while the canvas
/// moves under it; an open popover over them.
pub(crate) fn panels(
    p: &mut Painter<'_>,
    app: &App,
    l: &StudioLayout,
    now: Timestamp,
    carried: (f64, f64),
) {
    let tokens = p.tokens;
    sources(p, app, l, app.sources_open(now), now);
    // The lens grows out of the source as it is chosen, and goes back
    // into it.
    let start = p.len();
    let mut drawn = None;
    if let Some(r) = l.lens {
        let (dx, dy) = (p.dx, p.dy);
        p.dx += carried.0;
        p.dy += carried.1;
        let glint = app.glint.sample(tokens, now);
        p.glass_glint(
            "lens",
            r,
            tokens.shape.radius_lg,
            Surface::Popover,
            glint,
            1.0,
        );
        lens_controls(p, app, l, now);
        ring_among(p, app, || l.lens_targets());
        p.dx = dx;
        p.dy = dy;
        drawn = app.studio.selected.map(Open::Lens);
    }
    p.present(start, Slot::Lens, drawn, &app.presence, now);
    // A popover grows from the button it opened from, and goes back.
    let start = p.len();
    let mut drawn = None;
    if let Some(pop) = &l.popover {
        p.glass_item("popover", pop.rect, tokens.shape.radius_lg, Surface::Menu);
        game_rows(p, app, pop);
        add_rows(p, app, pop);
        pick_rows(p, app, pop);
        picker_controls(p, app, pop);
        words_controls(p, app, pop, now);
        slides_controls(p, app, pop, now);
        separate_control(p, app, pop, now);
        scene_controls(p, app, pop);
        transform_controls(p, app, pop, now);
        strip_controls(p, app, pop, now);
        output_controls(p, app, pop, now);
        labels(p, &pop.labels);
        popover_ring(p, app, pop);
        drawn = app
            .popover
            .as_ref()
            .map(|pop| Open::Popover(std::mem::discriminant(pop)));
    }
    p.present(start, Slot::Popover, drawn, &app.presence, now);
}

/// `a` at 0, `b` at 1, and on past either end.
fn lerp(a: Rect, b: Rect, k: f64) -> Rect {
    let mix = |x: f64, y: f64| x + (y - x) * k;
    Rect::new(mix(a.x, b.x), mix(a.y, b.y), mix(a.w, b.w), mix(a.h, b.h))
}

/// The sources' glass `k` open: the handle on the canvas's
/// foot at 0, the list's glass at 1, between them while they come and go, its
/// corners rounding from a control's to the list's. Closed, the handle's meter,
/// fading as the glass opens; open, the list, coming in as it lands, kept at the
/// glass's middle and cut to it. The glyph is carried between its two places over
/// both.
fn sources(p: &mut Painter<'_>, app: &App, l: &StudioLayout, k: f64, now: Timestamp) {
    let tokens = p.tokens;
    let (surface, radius) = if l.docked {
        (Surface::Chrome, tokens.shape.radius_sm)
    } else {
        (Surface::Card, tokens.shape.radius_lens)
    };
    let (from, to) = (l.button, l.sheet);
    let glass = lerp(from, to, k);
    let handle = tokens.shape.radius_sm;
    let round = handle + (radius - handle) * k.clamp(0.0, 1.0);
    p.glass_glint("sources", glass, round, surface, None, 1.0);
    let (whole, dx, dy) = (p.alpha, p.dx, p.dy);
    let (gx, gy) = glass.center();
    let closed = (1.0 - 2.0 * k).clamp(0.0, 1.0);
    if closed > 0.0 {
        let (bx, by) = from.center();
        (p.dx, p.dy, p.alpha) = (dx + gx - bx, dy + gy - by, whole * closed);
        button(p, app, l, now);
    }
    let (sx, sy) = to.center();
    let (ox, oy) = (gx - sx, gy - sy);
    let open = (2.0 * k - 1.0).clamp(0.0, 1.0);
    if open > 0.0 {
        (p.dx, p.dy, p.alpha) = (dx + ox, dy + oy, whole * open);
        let mark = p.mark();
        chooser(p, app, l);
        video_button(p, app, l);
        plus_button(p, app, l);
        source_rows(p, app, l);
        let gain = strip_rows(p, app, l, now);
        let (top, foot) = (l.view.y + p.dy, l.view.y + l.view.h + p.dy);
        p.cut_outside(mark, top, foot);
        // The keyboard's ring, cut a step out, so it goes whole round a row at the
        // view's edge; the glyph and the scenes draw their own. A
        // fader's gain over it.
        let rung = p.mark();
        ring_among(p, app, || {
            let mut list = l.listed();
            list.retain(|(_, t)| {
                !matches!(t, Target::Shown(_) | Target::Scene(_) | Target::AddScene)
            });
            list
        });
        let s = tokens.space.xs;
        p.cut_outside(rung, top - s, foot + s);
        let tag = p.mark();
        gain_tags(p, app, gain, now);
        p.cut_outside(tag, top, foot);
        if k != 1.0 {
            let edge = Rect::new(glass.x + dx, glass.y + dy, glass.w, glass.h);
            p.keep_within(mark, (edge.x, edge.x + edge.w), (edge.y, edge.y + edge.h));
        }
    }
    (p.dx, p.dy, p.alpha) = (dx, dy, whole);
    glyph(p, app, l, k, (ox, oy));
    scenes(p, app, l, k, (ox, oy), now);
}

/// The closed sources' handle: a quiet fill under the pointer, and the meter of what
/// the clip hears (its glyph is drawn by [`glyph`]).
fn button(p: &mut Painter<'_>, app: &App, l: &StudioLayout, now: Timestamp) {
    let tokens = p.tokens;
    if app.hover == Target::Shown(Panel::Sources) {
        p.fill(
            "sources hover",
            l.opener,
            tokens.shape.radius_sm,
            Ink::Fill,
            1.0,
        );
    }
    for b in glint_ui::meter::bars(l.meter, loudest(app, now, tokens), 1.0, tokens) {
        p.fill(b.id, b.rect, b.radius, b.ink, b.opacity);
    }
}

/// What the clip hears, left and right: at each moment the loudest of the
/// sources that are not muted. Silent while the window is away, as every meter is
/// unless they run in the background too: their levels are not asked for
/// then, and none are drawn.
fn loudest(app: &App, now: Timestamp, tokens: &Tokens) -> [Side; 2] {
    let mut out = Needles::default().sample(now, tokens);
    if !app.meters_run() {
        return out;
    }
    for (source, strip) in app.strips() {
        let Some(needles) = app.levels.get(&source.id()).filter(|_| !strip.muted) else {
            continue;
        };
        for (side, level) in out.iter_mut().zip(needles.sample(now, tokens)) {
            side.rms = side.rms.max(level.rms);
            side.peak = side.peak.max(level.peak);
            side.hold = side.hold.max(level.hold);
        }
    }
    out
}

/// The sources' glyph `k` open: at the handle's start while they are closed; on the
/// list's first line while it is open, lit, where a press folds it back. Carried
/// between the two as the glass moves, landing with the list (`carry`, how far the
/// list is moved to keep to the glass); gone while that line is scrolled away.
fn glyph(p: &mut Painter<'_>, app: &App, l: &StudioLayout, k: f64, carry: (f64, f64)) {
    let tokens = p.tokens;
    let f = l.fold;
    let seen = f.y >= l.view.y && f.y + f.h <= l.view.y + l.view.h;
    let to = Rect::new(f.x + carry.0, f.y + carry.1, f.w, f.h);
    let at = lerp(l.glyph, to, k);
    let lit = k.clamp(0.0, 1.0) * f64::from(u8::from(seen));
    let rest = (1.0 - k).clamp(0.0, 1.0);
    // The keyboard's ring rides the glyph: round the handle's glyph and meter
    // closed, round the glyph open.
    let opens = Target::Shown(Panel::Sources);
    ring(p, app, opens, lerp(l.opener, to, k), (lit + rest).min(1.0));
    if lit > 0.0 {
        p.chosen("fold", at, tokens.shape.radius_sm, lit);
        p.icon("sources", Icon::Layers, at.center(), Ink::Accent, lit);
    }
    if rest > 0.0 {
        let ink = if app.hover == Target::Shown(Panel::Sources) {
            Ink::Primary
        } else {
            Ink::Secondary
        };
        p.icon("sources", Icon::Layers, at.center(), ink, rest);
    }
}

/// The scenes, carried between the handle and the list's first line as
/// the glyph is (a scene in only one of the two places fades with it): each one's
/// number or name, lit where the pill is, which glides to the scene shown (with
/// reduced motion it fades across); then the button that adds one.
fn scenes(
    p: &mut Painter<'_>,
    app: &App,
    l: &StudioLayout,
    k: f64,
    carry: (f64, f64),
    now: Timestamp,
) {
    use std::collections::{BTreeMap, BTreeSet};
    let tokens = p.tokens;
    let (s, radius) = (&tokens.space, tokens.shape.radius_sm);
    let f = l.fold;
    let seen = f.y >= l.view.y && f.y + f.h <= l.view.y + l.view.h;
    let closed = (1.0 - k).clamp(0.0, 1.0);
    let open = k.clamp(0.0, 1.0) * f64::from(u8::from(seen));
    let moved = |r: Rect| Rect::new(r.x + carry.0, r.y + carry.1, r.w, r.h);
    let [here, there] = &l.scenes;
    let from: BTreeMap<usize, Rect> = here.segments.iter().copied().collect();
    let to: BTreeMap<usize, Rect> = there
        .segments
        .iter()
        .map(|(i, r)| (*i, moved(*r)))
        .collect();
    let both = |a: Rect, b: Rect| (lerp(a, b, k), (closed + open).min(1.0));
    let drawn: Vec<(usize, Rect, f64)> = from
        .keys()
        .chain(to.keys())
        .copied()
        .collect::<BTreeSet<_>>()
        .into_iter()
        .filter_map(|i| {
            let (r, a) = match (from.get(&i), to.get(&i)) {
                (Some(a), Some(b)) => both(*a, *b),
                (Some(a), None) => (*a, closed),
                (None, Some(b)) => (*b, open),
                (None, None) => return None,
            };
            Some((i, r, a))
        })
        .collect();
    let lit = pill(p, app, &drawn, now);
    let size = tokens.type_.body;
    for ((i, r, a), lit) in drawn.iter().zip(lit) {
        let Some(scene) = app.studio.profile.scenes.get(*i) else {
            continue;
        };
        let hover = app.hover == Target::Scene(*i);
        if hover && !lit {
            p.fill("scene hover", *r, radius, Ink::Fill, *a);
        }
        ring(p, app, Target::Scene(*i), *r, *a);
        let ink = if lit {
            Ink::Accent
        } else if hover {
            Ink::Primary
        } else {
            Ink::Secondary
        };
        let name = if scene.name.trim().is_empty() {
            (i + 1).to_string()
        } else {
            scene.name.clone()
        };
        let (room, cy) = ((r.w - 2.0 * s.sm).max(0.0), r.y + r.h / 2.0);
        let width = p.text_width(&name, size, Weight::Regular);
        if width <= room {
            let x = r.x + (r.w - width) / 2.0;
            p.text("scene", &name, size, Weight::Regular, x, cy, ink, *a);
        } else {
            let x = r.x + s.sm;
            p.text_within("scene", &name, size, Weight::Regular, x, cy, room, ink, *a);
        }
    }
    let add = match (here.add, there.add) {
        (Some(a), Some(b)) => Some(both(a, moved(b))),
        (Some(a), None) => Some((a, closed)),
        (None, Some(b)) => Some((moved(b), open)),
        (None, None) => None,
    };
    if let Some((r, a)) = add {
        let hover = app.hover == Target::AddScene;
        if hover {
            p.fill("add scene hover", r, radius, Ink::Fill, a);
        }
        let ink = if hover { Ink::Primary } else { Ink::Secondary };
        p.icon("add scene", Icon::Plus, r.center(), ink, a);
        ring(p, app, Target::AddScene, r, a);
    }
}

/// The pill over the scenes `drawn` (each one's place in the profile, where it is
/// drawn, how strongly), on its way to the scene shown: the tabs' selection, as
/// strong as the shown scene is drawn. Which of them it lights.
fn pill(p: &mut Painter<'_>, app: &App, drawn: &[(usize, Rect, f64)], now: Timestamp) -> Vec<bool> {
    use glint_ui::pill::{along, liquid};
    let tokens = p.tokens;
    let radius = tokens.shape.radius_sm;
    let mut lit = vec![false; drawn.len()];
    let Some(shown) = app.studio.profile.shown_index() else {
        return lit;
    };
    let Some(strength) = drawn.iter().find(|d| d.0 == shown).map(|d| d.2) else {
        return lit;
    };
    let places: Vec<Rect> = drawn.iter().map(|d| d.1).collect();
    let first = drawn.first().map_or(0.0, |d| d.0 as f64);
    let light = |lit: &mut Vec<bool>, r: Rect| {
        let (cx, _) = r.center();
        for (on, place) in lit.iter_mut().zip(&places) {
            *on = (cx - place.center().0).abs() < place.w / 2.0;
        }
    };
    if let Some((from, k)) = app.scene_pill.fading(tokens, now) {
        let a = along(&places, from - first);
        let b = along(&places, shown as f64 - first);
        if let Some(r) = a {
            p.chosen("scene shown", r, radius, (1.0 - k) * strength);
        }
        if let Some(r) = b {
            p.chosen("scene shown", r, radius, k * strength);
        }
        if let Some(r) = if k < 0.5 { a } else { b } {
            light(&mut lit, r);
        }
    } else {
        // A drop: its front leads and lights the scene it goes to.
        let (back, front) = app.scene_pill.span(shown as f64, now, tokens);
        if let Some(r) = liquid(&places, (back - first, front - first), tokens) {
            p.chosen("scene shown", r, radius, strength);
        }
        if let Some(r) = along(&places, front - first) {
            light(&mut lit, r);
        }
    }
    lit
}

/// Each group's one-word label.
fn labels(p: &mut Painter<'_>, labels: &[(&'static str, (f64, f64))]) {
    let size = p.tokens.type_.label;
    for (label, (x, y)) in labels {
        p.text(
            "label",
            label,
            size,
            Weight::Regular,
            *x,
            *y,
            Ink::Secondary,
            1.0,
        );
    }
}

/// A button that opens a popover: lit while it is open; its glyph the
/// accent while something behind it is set away from where it starts.
fn popover_button(
    p: &mut Painter<'_>,
    id: &'static str,
    r: Rect,
    open: bool,
    hover: bool,
    set: bool,
) {
    state(p, id, r, open, hover);
    let ink = if open || set {
        Ink::Accent
    } else {
        Ink::Secondary
    };
    p.icon(id, Icon::System, r.center(), ink, 1.0);
}

/// The button to the game's video: set while the game's size or rate differs
/// from System's.
fn video_button(p: &mut Painter<'_>, app: &App, l: &StudioLayout) {
    let Some(r) = l.video else {
        return;
    };
    let open = app.popover == Some(Popover::Video);
    popover_button(
        p,
        "video",
        r,
        open,
        app.hover == Target::Video,
        app.own_video(),
    );
}

/// A strip's glyph and name: the edited game's, the mic's device, or the app's
/// program.
fn strip_name(app: &App, source: &Source) -> (Icon, String) {
    match source {
        Source::Game => {
            let name = app.editing_name();
            let name = if name.is_empty() {
                strings::SOURCE_GAME.to_owned()
            } else {
                name
            };
            (Icon::Gamepad, name)
        }
        Source::Mic => crate::system_view::track_name(app, 1),
        Source::App(exe) => {
            let apps = &app.config.audio.apps;
            match apps
                .iter()
                .position(|a| a.exe.trim().eq_ignore_ascii_case(exe))
            {
                Some(i) => crate::system_view::track_name(app, 2 + i),
                None => (Icon::App, exe.clone()),
            }
        }
    }
}

/// A gain as a mixer writes it: `0.0 dB`, `+3.5 dB`, `−6.0 dB`, or `−∞` for off.
pub fn gain_text(gain: f32) -> String {
    let db = f64::from(glint_core::mixer::db(gain));
    if !db.is_finite() {
        return strings::SILENT_DB.to_owned();
    }
    let tenths = (db * 10.0).round() / 10.0;
    let sign = if tenths > 0.0 {
        "+"
    } else if tenths < 0.0 {
        strings::MINUS
    } else {
        ""
    };
    format!("{sign}{:.1} {}", tenths.abs(), strings::DB)
}

/// The open strip's controls in its popover: whose it is, mono, balance (its delay
/// is a field, drawn with the others).
fn strip_controls(p: &mut Painter<'_>, app: &App, l: &PopoverLayout, now: Timestamp) {
    let tokens = p.tokens;
    let (t, s) = (&tokens.layout, &tokens.space);
    let Some((_, source, strip)) = app.selected_strip() else {
        return;
    };
    if l.mono.is_none() {
        return;
    }
    // Every track, the ones it is in lit.
    for (i, k, r) in &l.routes {
        route_chip(p, app, (*i, *k), *r, strip.routes(*k), now);
    }
    let own = app.owns(&source);
    let game = app.editing_shown();
    let parts: Vec<crate::widgets::Segment<'_>> = l
        .links
        .iter()
        .map(|(mine, r)| crate::widgets::Segment {
            rect: *r,
            word: if *mine {
                game.as_str()
            } else {
                strings::ALL_GAMES
            },
            on: own == *mine,
            hover: app.hover == Target::Link(*mine),
        })
        .collect();
    crate::widgets::segments(p, &parts, 1.0, None);
    let desktop = app.config.audio.desktop;
    for (r, target, on) in [
        (l.desktop, Target::DesktopSound, desktop),
        (l.mono, Target::Mono, strip.mono),
    ] {
        let Some(r) = r else { continue };
        let at = switch_place(r, tokens);
        let thumb = crate::widgets::Thumb::of(app, target, on, now);
        crate::widgets::switch(p, at, thumb, app.hover == target, 1.0);
    }
    if let Some(r) = l.balance {
        // Filled from the middle toward the side it leans to.
        let track = Rect::new(r.x, r.y + r.h / 2.0 - s.xs / 2.0, r.w, s.xs);
        let round = track.h / 2.0;
        p.fill("balance track", track, round, Ink::Line, 1.0);
        let middle = r.x + r.w / 2.0;
        let at = middle + f64::from(strip.balance) * r.w / 2.0;
        p.fill(
            "balance value",
            Rect::new(middle.min(at), track.y, (at - middle).abs(), track.h),
            round,
            Ink::Accent,
            1.0,
        );
        p.fill(
            "balance middle",
            Rect::new(
                middle - t.hairline / 2.0,
                r.y + s.sm,
                t.hairline,
                r.h - 2.0 * s.sm,
            ),
            0.0,
            Ink::Line,
            1.0,
        );
        // The bar every slider shares.
        let look = &tokens.slider;
        let grip = crate::view::Grip::of(app, Target::Balance(0.0), now);
        let tall = grip.tall(look);
        p.fill(
            "balance knob",
            Rect::centered(at, r.y + r.h / 2.0, look.bar_width, tall),
            look.bar_width / 2.0,
            Ink::Primary,
            1.0,
        );
    }
}

/// The hand's wash, or the accent when on; and the ink for what sits on it.
fn state(p: &mut Painter<'_>, id: &'static str, r: Rect, on: bool, hover: bool) -> Ink {
    lit(p, (id, "state hover"), r, on, hover)
}

/// [`state`], its fills named `on` and `hover`: one named a wash comes and goes with
/// the hand.
fn lit(
    p: &mut Painter<'_>,
    (chosen, wash): (&'static str, &'static str),
    r: Rect,
    on: bool,
    hover: bool,
) -> Ink {
    let radius = p.tokens.shape.radius_sm;
    if on {
        p.chosen(chosen, r, radius, 1.0);
        Ink::Accent
    } else {
        if hover {
            p.fill(wash, r, radius, Ink::Fill, 1.0);
        }
        Ink::Primary
    }
}

/// The button that offers the sources to add: lit while its popover is open.
fn plus_button(p: &mut Painter<'_>, app: &App, l: &StudioLayout) {
    let Some(r) = l.plus else {
        return;
    };
    let open = matches!(
        app.popover,
        Some(
            Popover::Add
                | Popover::Windows
                | Popover::Devices
                | Popover::Displays
                | Popover::Sounds
        )
    );
    state(p, "plus", r, open, app.hover == Target::Plus);
    let ink = if open { Ink::Accent } else { Ink::Secondary };
    p.icon("plus", Icon::Plus, r.center(), ink, 1.0);
}

fn chooser(p: &mut Painter<'_>, app: &App, l: &StudioLayout) {
    let tokens = p.tokens;
    let (t, s) = (&tokens.layout, &tokens.space);
    let r = l.chooser;
    let open = app.popover == Some(Popover::Games);
    let ink = state(
        p,
        "chooser hover",
        r,
        false,
        app.hover == Target::Chooser || open,
    );
    // What narrows the open list takes the name's place, a caret after it.
    let typed = open && !app.game_filter.is_empty();
    let name = app.editing_shown();
    let name = if typed {
        app.game_filter.clone()
    } else if name.is_empty() {
        strings::DEFAULT_PROFILE.to_owned()
    } else {
        name
    };
    let (size, x, cy) = (tokens.type_.title, r.x + s.md, r.y + r.h / 2.0);
    let room = r.w - s.md - t.row;
    p.text_within(
        "profile",
        &name,
        size,
        Weight::Medium,
        x,
        cy,
        room,
        if typed { Ink::Primary } else { ink },
        1.0,
    );
    if typed {
        let width = p.text_width(&name, size, Weight::Medium).min(room);
        p.fill(
            "caret",
            Rect::new(x + width + 1.0, cy - size * 0.6, t.hairline, size * 1.2),
            0.0,
            Ink::Accent,
            1.0,
        );
    }
    let icon = if open { Icon::Up } else { Icon::Down };
    p.icon(
        "chooser",
        icon,
        (r.x + r.w - t.row / 2.0, r.y + r.h / 2.0),
        Ink::Secondary,
        1.0,
    );
}

/// The games to edit, in the popover, each with its icon (or its initial): the
/// one edited is lit, and a hairline parts the groups where one column holds both.
fn game_rows(p: &mut Painter<'_>, app: &App, l: &PopoverLayout) {
    let tokens = p.tokens;
    let (s, t) = (&tokens.space, &tokens.layout);
    let editing = app.editing_exe();
    let chooser = app.chooser();
    let at = |i: usize| l.games.iter().find(|(k, _)| *k == i).map(|(_, r)| *r);
    for &i in &chooser.lines {
        if let (Some(above), Some(r)) = (at(i - 1), at(i))
            && (above.x - r.x).abs() < 1e-6
        {
            let y = (above.y + above.h + r.y) / 2.0;
            let line = Rect::new(
                r.x + s.md,
                y - t.hairline / 2.0,
                r.w - 2.0 * s.md,
                t.hairline,
            );
            p.fill("games between", line, 0.0, Ink::Line, 1.0);
        }
    }
    for (i, r) in &l.games {
        let Some(game) = chooser.games.get(*i) else {
            continue;
        };
        let on = game.exe.eq_ignore_ascii_case(&editing);
        let ink = state(p, "game row", *r, on, app.hover == Target::Choose(*i));
        // Every name starts after the icons' column, the default's too.
        let side = t.game_icon;
        let mark = Rect::new(r.x + s.md, r.y + (r.h - side) / 2.0, side, side);
        let text = Rect::new(mark.x + side + s.sm - s.md, r.y, r.w - side - s.sm, r.h);
        if game.exe.is_empty() {
            row_name(p, "game", strings::DEFAULT_PROFILE, text, ink);
            continue;
        }
        let name = app.games.name(&game.name, &game.exe);
        crate::clips_view::emblem(p, app, name, mark, 1.0);
        row_name(p, "game", name, text, ink);
    }
}

/// A popover row's name, on one line inside its margins.
fn row_name(p: &mut Painter<'_>, id: &'static str, name: &str, r: Rect, ink: Ink) {
    let (body, md) = (p.tokens.type_.body, p.tokens.space.md);
    let (x, cy, room) = (r.x + md, r.y + r.h / 2.0, r.w - 2.0 * md);
    p.text_within(id, name, body, Weight::Regular, x, cy, room, ink, 1.0);
}

/// A source's glyph and name as the layers panel shows it: a picture or video by
/// its file, a slideshow by its folder, a window by its app, a text by its first
/// line, a device by its name, a display by its number, else its kind's word.
pub(crate) fn source_face(app: &App, source: &glint_core::scene::Source) -> (Icon, String) {
    let (icon, word) = kind_name(source.kind);
    let name = match source.kind {
        Kind::Image | Kind::Video => std::path::Path::new(&source.path)
            .file_stem()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| word.to_owned()),
        // A slideshow by its folder's name.
        Kind::Slideshow => std::path::Path::new(&source.path)
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| word.to_owned()),
        Kind::Window => window_name(app, &source.target),
        // A text by its first line.
        Kind::Text => source
            .text
            .words
            .lines()
            .find(|l| !l.trim().is_empty())
            .unwrap_or(word)
            .to_owned(),
        // A device by its name, as Windows lists it.
        Kind::Device if !source.target.is_empty() => source.target.clone(),
        Kind::Display => display_name(app, &source.target),
        _ => word.to_owned(),
    };
    (icon, name)
}

/// The app whose window `exe` is, by its name while it has one open.
fn window_name(app: &App, exe: &str) -> String {
    let mut windows = app.studio.windows.iter();
    windows
        .find(|w| w.exe.eq_ignore_ascii_case(exe))
        .map(|w| w.name.clone())
        .unwrap_or_else(|| exe.trim_end_matches(".exe").to_owned())
}

/// A source kind's glyph and one-word name.
pub(crate) fn kind_name(kind: Kind) -> (Icon, &'static str) {
    match kind {
        Kind::Game => (Icon::Gamepad, strings::SOURCE_GAME),
        Kind::Webcam => (Icon::Camera, strings::SOURCE_CAMERA),
        Kind::Image => (Icon::Image, strings::SOURCE_IMAGE),
        Kind::Display => (Icon::Display, strings::SOURCE_DISPLAY),
        Kind::Window => (Icon::Window, strings::SOURCE_WINDOW),
        Kind::Color => (Icon::Color, strings::SOURCE_COLOR),
        Kind::Text => (Icon::Text, strings::SOURCE_TEXT),
        Kind::Slideshow => (Icon::Slideshow, strings::SOURCE_SLIDESHOW),
        Kind::Video => (Icon::Video, strings::SOURCE_VIDEO),
        Kind::Device => (Icon::Device, strings::SOURCE_DEVICE),
    }
}

/// The apps whose window can be added, or the devices, by name, as the games to
/// edit are listed.
fn pick_rows(p: &mut Painter<'_>, app: &App, l: &PopoverLayout) {
    let windows = app.studio.addable_windows();
    let devices = app.studio.addable_devices();
    let displays: Vec<String> = app
        .studio
        .addable_displays()
        .iter()
        .map(|target| display_name(app, target))
        .collect();
    let sounds = app.addable_sounds();
    let rows = l.windows.iter().filter_map(|(i, r)| {
        let name = windows.get(*i)?.name.as_str();
        Some((name, *r, Target::AddWindow(*i)))
    });
    let rows = rows.chain(
        l.devices
            .iter()
            .filter_map(|(i, r)| Some((*devices.get(*i)?, *r, Target::AddDevice(*i)))),
    );
    let rows = rows.chain(l.displays.iter().filter_map(|(i, r)| {
        let name = displays.get(*i)?.as_str();
        Some((name, *r, Target::AddDisplay(*i)))
    }));
    let rows = rows.chain(l.sounds.iter().filter_map(|(i, r)| {
        let name = sounds.get(*i)?.name.as_str();
        Some((name, *r, Target::AddSound(*i)))
    }));
    for (name, r, target) in rows {
        let ink = state(p, "pick row", r, false, app.hover == target);
        row_name(p, "pick name", name, r, ink);
    }
    capture_rows(p, app, l);
}

/// What the selected source can capture, by name: what it does now with its check.
fn capture_rows(p: &mut Painter<'_>, app: &App, l: &PopoverLayout) {
    let t = &p.tokens.layout;
    let kind = app.studio.selected_kind();
    let captures = app.studio.captures(&app.config.webcam);
    for (i, r) in &l.captures {
        let Some(c) = captures.get(*i) else {
            continue;
        };
        let name = match (&c.target, kind) {
            (None, _) => strings::OFF.to_owned(),
            (Some(name), Some(Kind::Display)) => display_name(app, name),
            (Some(name), Some(Kind::Window)) => window_name(app, name),
            (Some(name), _) => name.clone(),
        };
        let ink = state(p, "pick row", *r, false, app.hover == Target::Capture(*i));
        let room = Rect::new(r.x, r.y, (r.w - t.row).max(0.0), r.h);
        row_name(p, "pick name", &name, room, ink);
        if c.on {
            let at = (r.x + r.w - t.row / 2.0, r.y + r.h / 2.0);
            p.icon("pick check", Icon::Check, at, Ink::Accent, 1.0);
        }
    }
}

/// A display by its number (`\\.\DISPLAY2`: "Display 2"). The main one, named by
/// nothing, takes its own number while there are others, so the chooser and the
/// layers name it alike; alone, it is just the display.
fn display_name(app: &App, target: &str) -> String {
    let word = strings::SOURCE_DISPLAY;
    let displays = &app.studio.displays;
    let device = glint_core::ipc::display_named(displays, target).map_or(target, |d| &d.name);
    match display_number(device) {
        Some(number) if !target.is_empty() || displays.len() > 1 => format!("{word} {number}"),
        _ => word.to_owned(),
    }
}

/// A display's number, from its device name (`\\.\DISPLAY2`: 2).
fn display_number(target: &str) -> Option<&str> {
    let digits = target.trim_end_matches(|c: char| c.is_ascii_digit());
    let number = &target[digits.len()..];
    (!number.is_empty()).then_some(number)
}

/// The kinds of source to add, in the popover: each its glyph and name.
fn add_rows(p: &mut Painter<'_>, app: &App, l: &PopoverLayout) {
    let tokens = p.tokens;
    let t = &tokens.layout;
    let sound = l
        .sound
        .map(|r| (r, Target::Sounds, Icon::Speaker, strings::SOURCE_SOUND));
    let kinds = l.adds.iter().map(|(kind, r)| {
        let (icon, word) = kind_name(*kind);
        (*r, Target::Add(*kind), icon, word)
    });
    for (r, target, icon, word) in kinds.chain(sound) {
        let r = &r;
        let ink = state(p, "add row", *r, false, app.hover == target);
        let cy = r.y + r.h / 2.0;
        p.icon("add", icon, (r.x + t.row / 2.0, cy), ink, 1.0);
        p.text_within(
            "add kind",
            word,
            tokens.type_.body,
            Weight::Regular,
            r.x + t.row,
            cy,
            (r.w - t.row).max(0.0),
            ink,
            1.0,
        );
    }
}

/// Each picture source's glyph, name and eye; the selected one lit.
fn source_rows(p: &mut Painter<'_>, app: &App, l: &StudioLayout) {
    let tokens = p.tokens;
    let (t, s) = (&tokens.layout, &tokens.space);
    let sources = &app.studio.profile.sources();
    for row in &l.rows {
        let Some(source) = sources.get(row.index) else {
            continue;
        };
        // Lit as it is, not with the hand's wash: its source pointed at on the
        // canvas lights it too, with no hand on it.
        let ink = lit(
            p,
            ("source row", "source row"),
            row.row,
            app.studio.selected == Some(row.index),
            // Lit too while the pointer is on its source on the canvas.
            app.hover == Target::Source(row.index) || app.pointed == Some(row.index),
        );
        // A hidden source is inactive, its eye says so: whole, in secondary ink,
        // unless it is the one selected.
        let selected = app.studio.selected == Some(row.index);
        let reads = Reads::unless(source.visible || selected, Reads::Inactive);
        let (ink, shown) = reads.ink(ink, tokens);
        let r = row.row;
        let (icon, name) = source_face(app, source);
        let cy = r.y + r.h / 2.0;
        p.icon("source", icon, (r.x + t.row / 2.0, cy), ink, shown);
        if l.named {
            p.text_within(
                "source name",
                &name,
                tokens.type_.body,
                Weight::Regular,
                r.x + t.row,
                cy,
                (row.eye.x - s.sm - r.x - t.row).max(0.0),
                ink,
                shown,
            );
        }
        let eye = if source.visible {
            Icon::Visible
        } else {
            Icon::Hidden
        };
        p.icon("eye", eye, row.eye.center(), ink, shown);
    }
}

/// Each sound: (for a source that is only sound) its glyph and name, its meter
/// with the fader's knob on the same axis, its gain, its mute, its settings and its
/// tracks; the strip whose exact gain shows, for [`gain_tags`].
fn strip_rows(p: &mut Painter<'_>, app: &App, l: &StudioLayout, now: Timestamp) -> Option<Gain> {
    let tokens = p.tokens;
    let (t, s) = (&tokens.layout, &tokens.space);
    let strips = app.strips();
    let open = app.selected_strip().map(|(i, ..)| i);
    // The strip whose exact gain shows: its gain, its fader's bar and its axis.
    let mut gain = None;
    for row in &l.strips {
        let Some((source, strip)) = strips.get(row.index) else {
            continue;
        };
        // The first line's middle (the tracks may sit on a second).
        let cy = row.axis.y + row.axis.h / 2.0;
        if let Some(name_rect) = row.name {
            let (icon, name) = strip_name(app, source);
            p.icon(
                "strip",
                icon,
                (name_rect.x + t.row / 2.0, cy),
                Ink::Primary,
                1.0,
            );
            if l.named {
                p.text_within(
                    "strip name",
                    &name,
                    tokens.type_.body,
                    Weight::Regular,
                    name_rect.x + t.row,
                    cy,
                    (name_rect.w - t.row - s.sm).max(0.0),
                    Ink::Primary,
                    1.0,
                );
            }
        }
        // The meter and the fader on one axis.
        let h = 2.0 * t.meter + t.hairline;
        let meter = Rect::new(row.axis.x, cy - h / 2.0, row.axis.w, h);
        // Alt-tabbed away, no level is asked for or drawn, unless the
        // meters run in the background too.
        let sides = app
            .levels
            .get(&source.id())
            .filter(|_| app.meters_run())
            .copied()
            .unwrap_or_default()
            .sample(now, tokens);
        // Muted, the sound is still measured but goes nowhere: inactive, the secondary ink in the full shape, never faded as a disabled
        // control is. Its glyph says so too.
        for b in glint_ui::meter::bars(meter, sides, 1.0, tokens) {
            let sound = !matches!(b.ink, Ink::Fill | Ink::Line);
            let ink = if strip.muted && sound {
                Ink::Secondary
            } else {
                b.ink
            };
            p.fill(b.id, b.rect, b.radius, ink, b.opacity);
        }
        // The fader is the meter's own: what it lets through is lit
        // faintly up to a slim bar, and past it the meter sits in the dark.
        let at = glint_ui::meter::fader_fraction(strip.gain, tokens);
        let x = row.axis.x + row.axis.w * at;
        let mixer = &tokens.slider;
        p.fill(
            "fader reach",
            Rect::new(meter.x, meter.y, (x - meter.x).max(0.0), meter.h),
            t.meter / 2.0,
            Ink::Primary,
            mixer.reach,
        );
        // A bar: it grows taller under the hand and taller
        // still held, on its spring.
        let tall = crate::view::Grip::of(app, Target::Fader(row.index, 0.0), now).tall(mixer);
        let bar = Rect::centered(x, cy, mixer.bar_width, tall);
        // The hand's setting, not the sound: the only mark in the primary ink, past
        // both sides, cut out of the meter by a keyline of the window's ground.
        let rim = t.hairline;
        p.fill(
            "fader keyline",
            Rect::new(
                bar.x - rim,
                bar.y - rim,
                bar.w + 2.0 * rim,
                bar.h + 2.0 * rim,
            ),
            mixer.bar_width / 2.0 + rim,
            Ink::Background,
            tokens.look.keyline,
        );
        p.fill("fader", bar, mixer.bar_width / 2.0, Ink::Primary, 1.0);
        if app.gain_shown() == Some(row.index) {
            gain = Some((row.index, strip.gain, bar, row.axis));
        }
        let (icon, ink) = if strip.muted {
            (Icon::Silent, Ink::Close)
        } else {
            (Icon::Speaker, Ink::Secondary)
        };
        if app.hover == Target::StripMute(row.index) {
            p.fill(
                "mute hover",
                row.mute,
                tokens.shape.radius_sm,
                Ink::Fill,
                1.0,
            );
        }
        p.icon("strip mute", icon, row.mute.center(), ink, 1.0);
        // Set while the strip is the game's own, or mono, leaning or delayed.
        let set = app.owns(source) || strip.mono || strip.balance != 0.0 || strip.offset_ms > 0;
        popover_button(
            p,
            "strip settings",
            row.settings,
            open == Some(row.index),
            app.hover == Target::Strip(row.index),
            set,
        );
        for (k, r) in (1..=TRACKS).zip(row.tracks) {
            if r.w > 0.0 {
                route_chip(p, app, (row.index, k), r, strip.routes(k), now);
            }
        }
    }
    gain
}

/// The exact gain, in dB, of the strip whose fader is held, focused or under the
/// hand (`gain`: its place, gain, bar and axis): a tag over the bar that comes and
/// goes, over the rows and the keyboard's ring.
fn gain_tags(p: &mut Painter<'_>, app: &App, gain: Option<Gain>, now: Timestamp) {
    let start = p.len();
    let drawn = gain.map(|(index, level, bar, axis)| {
        gain_tag(p, level, bar, axis);
        Open::Gain(index)
    });
    p.present(start, Slot::Gain, drawn, &app.presence, now);
}

/// A strip whose exact gain shows: its place, its gain, its fader's bar and its axis.
type Gain = (usize, f32, Rect, Rect);

/// A strip's `gain` in dB in a tag over its fader's `bar`, kept within its `axis`.
fn gain_tag(p: &mut Painter<'_>, gain: f32, bar: Rect, axis: Rect) {
    let tokens = p.tokens;
    let s = &tokens.space;
    let text = gain_text(gain);
    let size = tokens.type_.label;
    let w = p.text_width(&text, size, Weight::Medium) + 2.0 * s.sm;
    let h = size * tokens.slider.tag_height;
    let x = bar.x + bar.w / 2.0;
    let tag = Rect::new(
        (x - w / 2.0).clamp(axis.x, axis.x + axis.w - w),
        bar.y - s.xs - h,
        w,
        h,
    );
    p.glass_item("gain tag", tag, h / 2.0, Surface::Popover);
    p.centered_sized("strip gain", &text, tag, size, Ink::Primary);
}

/// A track's chip, `on` while strip `i` is in track `k`: its number goes to the
/// accent with its chosen ground and back with it, on the hand's spring,
/// not a step ahead of it.
fn route_chip(
    p: &mut Painter<'_>,
    app: &App,
    (i, k): (usize, u8),
    r: Rect,
    on: bool,
    now: Timestamp,
) {
    let target = Target::Route(i, k);
    p.chip(r, on, app.hover == target);
    let lit = app.touch.chosen(target, on, now);
    let (number, size) = (k.to_string(), p.tokens.type_.body);
    let width = p.text_width(&number, size, Weight::Medium);
    let (x, cy) = (r.x + (r.w - width) / 2.0, r.y + r.h / 2.0);
    for (ink, opacity) in [(Ink::Secondary, 1.0 - lit), (Ink::Accent, lit)] {
        if opacity > 0.0 {
            p.text("track", &number, size, Weight::Medium, x, cy, ink, opacity);
        }
    }
}

/// The color picker: the square of saturation and value at its hue, the hue's
/// strip, and a knob at the color on each.
fn picker_controls(p: &mut Painter<'_>, app: &App, l: &PopoverLayout) {
    let (Some(shade), Some(strip)) = (l.shade, l.hue) else {
        return;
    };
    let Some(Popover::Color { hue }) = app.popover else {
        return;
    };
    let Some(source) = app
        .studio
        .selected
        .and_then(|i| app.studio.profile.sources().get(i))
    else {
        return;
    };
    let tokens = p.tokens;
    let t = &tokens.layout;
    let (saturation, value) = app.shade_of(&source.color);
    p.picture(
        false,
        "shade",
        shade,
        0.0,
        tokens.shape.radius_sm,
        &crate::app::shade_picture(hue),
        1.0,
    );
    // As thick as a slider's knob, so the ring sits on it as the knob does.
    let thick = t.handle * 1.4;
    let bar = Rect::new(strip.x, strip.y + (strip.h - thick) / 2.0, strip.w, thick);
    p.picture(
        false,
        "hues",
        bar,
        0.0,
        thick / 2.0,
        &crate::app::hue_picture(),
        1.0,
    );
    let at = (
        shade.x + shade.w * f64::from(saturation),
        shade.y + shade.h * (1.0 - f64::from(value)),
    );
    let color = crate::app::color_picture(&source.color);
    picker_knob(p, "shade knob", at, &color);
    let along = strip.x + strip.w * f64::from(hue) / 360.0;
    let pure = glint_core::scene::hex_of_hsv(f32::from(hue), 1.0, 1.0);
    let pure = crate::app::color_picture(&pure);
    picker_knob(p, "hue knob", (along, strip.y + strip.h / 2.0), &pure);
}

/// The camera's switch for a video of its own.
fn separate_control(p: &mut Painter<'_>, app: &App, l: &PopoverLayout, now: Timestamp) {
    let Some(r) = l.separate else {
        return;
    };
    let target = Target::SeparateFile;
    let strength = if crate::able::can(app, target) {
        1.0
    } else {
        p.tokens.look.disabled
    };
    let on = app.config.webcam.separate;
    let thumb = crate::widgets::Thumb::of(app, target, on, now);
    crate::widgets::switch(
        p,
        switch_place(r, p.tokens),
        thumb,
        app.hover == target,
        strength,
    );
}

/// A slideshow's paces, the chosen one lit, and its shuffle switch.
fn slides_controls(p: &mut Painter<'_>, app: &App, l: &PopoverLayout, now: Timestamp) {
    let Some(source) = app
        .studio
        .selected
        .and_then(|i| app.studio.profile.sources().get(i))
        .filter(|s| s.kind == Kind::Slideshow)
    else {
        return;
    };
    let words: Vec<String> = l
        .paces
        .iter()
        .map(|(ms, _)| format!("{} {}", ms / 1000, strings::SECONDS))
        .collect();
    let parts: Vec<crate::widgets::Segment<'_>> = l
        .paces
        .iter()
        .zip(&words)
        .map(|((ms, rect), word)| crate::widgets::Segment {
            rect: *rect,
            word,
            on: source.slides.every_ms == *ms,
            hover: app.hover == Target::Pace(*ms),
        })
        .collect();
    crate::widgets::segments(p, &parts, 1.0, None);
    if let Some(r) = l.shuffle {
        let at = switch_place(r, p.tokens);
        let hover = app.hover == Target::Shuffle;
        let thumb = crate::widgets::Thumb::of(app, Target::Shuffle, source.slides.shuffle, now);
        crate::widgets::switch(p, at, thumb, hover, 1.0);
    }
}

/// A text source's words, as a field: chosen while nothing is typed yet, then with
/// a caret after them; and its looks' switches.
fn words_controls(p: &mut Painter<'_>, app: &App, l: &PopoverLayout, now: Timestamp) {
    let Some(r) = l.words else {
        return;
    };
    let Some(source) = app
        .studio
        .selected
        .and_then(|i| app.studio.profile.sources().get(i))
        .filter(|s| s.kind == Kind::Text)
    else {
        return;
    };
    // One line here: a line break shows as a space.
    let shown = source.text.words.replace('\n', " ");
    let typing = app.words.as_ref().map(|w| w.fresh);
    text_field(p, r, &shown, typing, app.hover == Target::Words);
    for (look, r) in &l.looks {
        let on = match look {
            crate::studio::Look::Bold => source.text.bold,
            crate::studio::Look::Outline => source.text.outline,
            crate::studio::Look::Shadow => source.text.shadow,
        };
        let at = switch_place(*r, p.tokens);
        let thumb = crate::widgets::Thumb::of(app, Target::Look(*look), on, now);
        crate::widgets::switch(p, at, thumb, app.hover == Target::Look(*look), 1.0);
    }
}

/// The shown scene's popover: its name, typed in place, showing its
/// number while it has none; then earlier, later (each faint where it cannot go)
/// and remove (faint for the last scene).
fn scene_controls(p: &mut Painter<'_>, app: &App, l: &PopoverLayout) {
    let (Some(r), Some(tools)) = (l.scene_name, l.scene_tools) else {
        return;
    };
    let profile = &app.studio.profile;
    let Some(index) = profile.shown_index() else {
        return;
    };
    let name = &profile.scenes[index].name;
    let typing = app.scene_name.as_ref().map(|d| d.fresh);
    let shown = if name.is_empty() && typing != Some(false) {
        (index + 1).to_string()
    } else {
        name.clone()
    };
    text_field(p, r, &shown, typing, app.hover == Target::SceneName);
    let tokens = p.tokens;
    let [earlier, later, remove] = tools;
    let [to_earlier, to_later, removable] = l.scene_tools_live;
    for (id, rect, icon, target, enabled) in [
        (
            "earlier",
            earlier,
            Icon::Left,
            Target::MoveScene(false),
            to_earlier,
        ),
        (
            "later",
            later,
            Icon::Right,
            Target::MoveScene(true),
            to_later,
        ),
        (
            "remove scene",
            remove,
            Icon::Trash,
            Target::RemoveScene,
            removable,
        ),
    ] {
        if enabled && app.hover == target {
            p.fill("tool hover", rect, tokens.shape.radius_sm, Ink::Fill, 1.0);
        }
        let strength = if enabled { 1.0 } else { tokens.look.disabled };
        p.icon(id, icon, rect.center(), Ink::Primary, strength);
    }
}

/// A field of words typed in place: its fill, its edge (the
/// accent while typed in), `text` on one line, chosen while nothing is typed yet
/// (`typing` is `Some(fresh)` while it is typed in), then a caret.
fn text_field(p: &mut Painter<'_>, r: Rect, text: &str, typing: Option<bool>, hover: bool) {
    let tokens = p.tokens;
    let (t, s) = (&tokens.layout, &tokens.space);
    let radius = tokens.shape.radius_sm;
    p.ground("words", r, radius, hover);
    if typing.is_some() {
        p.outline(
            "words live",
            r,
            radius,
            Ink::Accent,
            tokens.look.chosen_edge,
            t.hairline,
        );
    } else {
        p.outline("words edge", r, radius, Ink::Line, 1.0, t.hairline);
    }
    let size = tokens.type_.body;
    let (x, cy) = (r.x + s.md, r.y + r.h / 2.0);
    let room = (r.w - 2.0 * s.md).max(0.0);
    // Typed in, its end shows, by the caret.
    let room = room - 2.0 * t.hairline;
    if typing == Some(false) {
        let width = p.text_tail(
            "words text",
            text,
            size,
            Weight::Regular,
            x,
            cy,
            room,
            Ink::Primary,
        );
        p.fill(
            "caret",
            Rect::new(x + width + 1.0, cy - size * 0.6, t.hairline, size * 1.2),
            0.0,
            Ink::Accent,
            1.0,
        );
    } else {
        let width = p.text_width(text, size, Weight::Regular).min(room);
        if typing.is_some() && !text.is_empty() {
            p.chosen_text("words chosen", x, cy, width, size);
        }
        p.text_within(
            "words text",
            text,
            size,
            Weight::Regular,
            x,
            cy,
            room,
            Ink::Primary,
            1.0,
        );
    }
}

/// A picker's knob at `at`: the color it stands on, inside a light rim and a dark
/// one, so it reads on any color.
fn picker_knob(p: &mut Painter<'_>, id: &'static str, at: (f64, f64), color: &Picture) {
    let t = &p.tokens.layout;
    let inner = t.handle * 0.7;
    let (focus, (x, y)) = (t.focus, at);
    for (radius, ink) in [
        (inner + 2.0 * focus, Ink::Background),
        (inner + focus, Ink::Primary),
    ] {
        let r = Rect::centered(x, y, 2.0 * radius, 2.0 * radius);
        p.fill(id, r, radius, ink, 1.0);
    }
    let dot = Rect::centered(x, y, 2.0 * inner, 2.0 * inner);
    p.picture(false, id, dot, 0.0, inner, color, 1.0);
}

/// The lens's controls: a color source's swatch, the mask shapes, the opacity's
/// glyph and slider, a layer forward and back (each faint at its end) and remove.
fn lens_controls(p: &mut Painter<'_>, app: &App, l: &StudioLayout, now: Timestamp) {
    let tokens = p.tokens;
    let t = &tokens.layout;
    let Some(index) = app.studio.selected else {
        return;
    };
    let sources = &app.studio.profile.sources();
    let Some(selected) = sources.get(index) else {
        return;
    };
    if let Some(r) = l.captures {
        let open = app.popover == Some(Popover::Captures);
        let ink = state(p, "captures", r, open, app.hover == Target::Captures);
        let (icon, _) = kind_name(selected.kind);
        p.icon("captures", icon, r.center(), ink, 1.0);
    }
    if let Some(r) = l.slides {
        let open = app.popover == Some(Popover::Slides);
        let ink = state(p, "slides", r, open, app.hover == Target::Slides);
        p.icon("slides", Icon::Slideshow, r.center(), ink, 1.0);
    }
    if let Some(r) = l.letters {
        let open = app.popover == Some(Popover::Words);
        let ink = state(p, "letters", r, open, app.hover == Target::Letters);
        p.icon("letters", Icon::Text, r.center(), ink, 1.0);
    }
    if let Some(r) = l.swatch {
        let open = matches!(app.popover, Some(Popover::Color { .. }));
        state(p, "swatch", r, open, app.hover == Target::Swatch);
        let side = r.w - 2.0 * tokens.space.sm;
        let (cx, cy) = r.center();
        let dot = Rect::centered(cx, cy, side, side);
        let made;
        let picture = if let Some(picture) = app.color_pictures.get(&selected.color) {
            picture
        } else {
            made = crate::app::color_picture(&selected.color);
            &made
        };
        p.picture(false, "swatch", dot, 0.0, side / 2.0, picture, 1.0);
        // A ring of its own, so a color like the glass's still shows its edge.
        let rim = tokens.look.swatch_rim;
        p.outline(
            "swatch rim",
            dot,
            side / 2.0,
            Ink::Secondary,
            rim,
            t.hairline,
        );
    }
    for (shape, r) in &l.masks {
        let on = selected.mask.shape == *shape;
        let ink = state(p, "mask", *r, on, app.hover == Target::Mask(*shape));
        let icon = match shape {
            Shape::Rect => Icon::MaskRect,
            Shape::Rounded => Icon::MaskRounded,
            Shape::Circle => Icon::MaskCircle,
            Shape::Chamfer => Icon::MaskChamfer,
        };
        let ink = if on { ink } else { Ink::Secondary };
        p.icon("mask", icon, r.center(), ink, 1.0);
    }
    if let Some(slider) = l.slider {
        let glyph = (slider.x - t.handle - t.row / 2.0, slider.y + slider.h / 2.0);
        p.icon("opacity", Icon::Opacity, glyph, Ink::Secondary, 1.0);
        let grip = crate::view::Grip::of(app, Target::Opacity(0.0), now);
        p.slider(slider, f64::from(selected.opacity), Reads::Live, grip);
    }
    if let Some(r) = l.transform {
        let open = app.popover == Some(Popover::Transform);
        let ink = state(p, "transform", r, open, app.hover == Target::Transform);
        p.icon("transform", Icon::Size, r.center(), ink, 1.0);
    }
    if let Some([forward, back, remove]) = l.tools {
        let [up, down, removable] = l.tools_live;
        for (id, rect, icon, target, enabled) in [
            ("forward", forward, Icon::Up, Target::Reorder(true), up),
            ("back", back, Icon::Down, Target::Reorder(false), down),
            ("remove", remove, Icon::Trash, Target::Remove, removable),
        ] {
            if enabled && app.hover == target {
                p.fill("tool hover", rect, tokens.shape.radius_sm, Ink::Fill, 1.0);
            }
            let strength = if enabled { 1.0 } else { tokens.look.disabled };
            p.icon(id, icon, rect.center(), Ink::Primary, strength);
        }
    }
}

/// The selection's mirrors, its alignment in its box, and its lock; its
/// numbers are fields, drawn with the rest.
fn transform_controls(p: &mut Painter<'_>, app: &App, l: &PopoverLayout, now: Timestamp) {
    let Some(source) = app
        .studio
        .selected
        .and_then(|i| app.studio.profile.sources().get(i))
    else {
        return;
    };
    let tr = &source.transform;
    for (across, r) in &l.mirrors {
        let on = if *across { tr.flip_x } else { tr.flip_y };
        let ink = state(p, "mirror", *r, on, app.hover == Target::Mirror(*across));
        let icon = if *across {
            Icon::MirrorAcross
        } else {
            Icon::MirrorDown
        };
        p.icon("mirror", icon, r.center(), ink, 1.0);
    }
    let t = &p.tokens.layout;
    let (dot, hairline) = (t.handle, t.hairline);
    // The grid's frame: the box the picture is held in.
    if let (Some(first), Some(last)) = (l.aligns.first(), l.aligns.last()) {
        let (a, b) = (first.1, last.1);
        let frame = Rect::new(a.x, a.y, b.x + b.w - a.x, b.y + b.h - a.y);
        let radius = p.tokens.shape.radius_sm;
        p.outline("align frame", frame, radius, Ink::Line, 1.0, hairline);
    }
    for (align, r) in &l.aligns {
        let on = tr.align == *align;
        let hover = app.hover == Target::Align(*align);
        let (cx, cy) = r.center();
        if hover && !on {
            p.fill("align hover", *r, p.tokens.shape.radius_xs, Ink::Fill, 1.0);
        }
        let ink = if on { Ink::Accent } else { Ink::Secondary };
        p.fill(
            "align",
            Rect::centered(cx, cy, dot, dot),
            dot / 2.0,
            ink,
            1.0,
        );
    }
    if let Some(r) = l.lock {
        let at = switch_place(r, p.tokens);
        let thumb = crate::widgets::Thumb::of(app, Target::Lock, tr.locked, now);
        crate::widgets::switch(p, at, thumb, app.hover == Target::Lock, 1.0);
    }
}

/// A popover's fields, and the video's cold glyphs and preview choices.
fn output_controls(p: &mut Painter<'_>, app: &App, l: &PopoverLayout, now: Timestamp) {
    let tokens = p.tokens;
    // The cold glyph says a change here restarts the encoder; it lights
    // while a cold change is applied.
    let cold = app
        .applied
        .filter(|(cold, _)| *cold)
        .is_some_and(|(_, at)| {
            let length = tokens.beats(tokens.tiers.common.max_beats);
            now.saturating_since(at) < length
        });
    for r in &l.cold {
        let ink = if cold { Ink::Accent } else { Ink::Secondary };
        p.icon("cold", Icon::Cold, r.center(), ink, 1.0);
    }
    for (field, r) in &l.fields {
        crate::widgets::field(p, app, *field, *r, 1.0);
    }
    let chosen = app.preview_choice();
    let words: Vec<String> = PREVIEWS
        .iter()
        .map(|(fps, _)| match fps {
            0 => strings::NATIVE.to_owned(),
            fps => fps.to_string(),
        })
        .collect();
    let parts: Vec<crate::widgets::Segment<'_>> = l
        .previews
        .iter()
        .map(|(j, r)| crate::widgets::Segment {
            rect: *r,
            word: words.get(*j).map_or("", String::as_str),
            on: chosen == Some(*j),
            hover: app.hover == Target::Preview(*j),
        })
        .collect();
    crate::widgets::segments(p, &parts, 1.0, None);
}
