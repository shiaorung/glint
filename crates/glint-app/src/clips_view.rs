//! The Clips tab's layout and look, pure: where the toolbar, the
//! headers and every card on screen go (and which targets they are), and the items
//! that draw them at `now`. Only cards in view are laid out and drawn, so a library
//! of thousands costs what one screen does.

use std::time::Duration;

use glint_core::clock::Timestamp;
use glint_core::config::TrackRole;
use glint_core::edits::{Aspect, Blend};
use glint_core::library::{Entry, Kind};
use glint_core::media::Codec;
use glint_core::tokens::{EasingName, Tokens};
use glint_ui::icons::Icon;
use glint_ui::motion::{Glint, GlintKind, Rest, Spring, Tween};
use glint_ui::scene::{Edge, Ink, Rect, Surface, WHOLE};
use glint_ui::strings;
use glint_ui::text::Weight;

use crate::able::Reads;
use crate::app::App;
use crate::clips::{Clips, Field, Opened};
use crate::editor::{Editor, Knob, Tool};
use crate::presence::{Open, Slot};
use crate::view::{Painter, Target};

// ---- The games' identities --------------------------------------------------------
// The library shows each game by the display name and icon found for it; the Clips
// tab asks only through these two functions.

/// The name `entry`'s game is shown by: its display name where one was found, else
/// its own (by its executable too in an engine's folder).
pub fn game_name<'a>(app: &'a App, entry: &'a Entry) -> &'a str {
    app.games.name(&entry.game, &entry.exe)
}

/// The icon the game shown as `name` is shown with, where one was found.
pub fn game_icon<'a>(app: &'a App, name: &str) -> Option<&'a glint_ui::scene::Picture> {
    app.games.icon(name)
}

/// A header in the list.
#[derive(Clone, Debug, PartialEq)]
pub enum Heading {
    /// A game's name, over its clips.
    Game(String),
}

/// A card on screen.
#[derive(Clone, Debug, PartialEq)]
pub struct Spot {
    /// The entry (an index into the library's entries).
    pub entry: usize,
    /// Its game's place in the list (an index into the layout's `bands`).
    pub group: usize,
    /// Where its picture rests.
    pub rect: Rect,
    /// Its caption under the picture: the title, else when it was taken.
    pub caption: Rect,
    /// When it was taken, as the caption says it.
    pub when: String,
}

impl Spot {
    /// The picture and its caption: what takes the pointer.
    pub fn whole(&self) -> Rect {
        let r = self.rect;
        Rect::new(r.x, r.y, r.w, self.caption.y + self.caption.h - r.y)
    }
}

/// A card's controls in a lens in its picture's top right corner:
/// the card under the pointer's, else the selected one's.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CardLens {
    /// The card's entry.
    pub entry: usize,
    /// Whether it is an export's: made to be taken somewhere, so it is copied and
    /// shown in its folder where a clip is starred and shared.
    pub export: bool,
    /// Whether its clip is under review: what is asked is whether it stays.
    pub review: bool,
    /// Its glass.
    pub rect: Rect,
    /// Star, or copy an export.
    pub star: Rect,
    /// Rename, in place on the card.
    pub rename: Rect,
    /// Share: open the clip with where it goes chosen; or reveal an export.
    pub share: Rect,
    /// Delete.
    pub trash: Rect,
}

impl CardLens {
    /// Its buttons, in order, with what each does.
    pub fn buttons(&self) -> [(Rect, Target); 4] {
        let i = self.entry;
        let (first, third) = if self.export {
            (Target::CardCopy(i), Target::CardReveal(i))
        } else {
            (Target::CardStar(i), Target::CardShare(i))
        };
        let (first, second) = if self.review {
            (Target::CardKeep(i), Target::CardStar(i))
        } else {
            (first, Target::CardRename(i))
        };
        [
            (self.star, first),
            (self.rename, second),
            (self.share, third),
            (self.trash, Target::CardTrash(i)),
        ]
    }

    /// The same lens `dx`, `dy` along: with its card, where the card glides.
    fn moved(self, dx: f64, dy: f64) -> Self {
        let by = |r: Rect| Rect::new(r.x + dx, r.y + dy, r.w, r.h);
        Self {
            rect: by(self.rect),
            star: by(self.star),
            rename: by(self.rename),
            share: by(self.share),
            trash: by(self.trash),
            ..self
        }
    }
}

/// The player, when a clip is open.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct PlayerLayout {
    /// Full screen, its place along the clip: the picture and a bar are all there is.
    pub theatre: Option<Rect>,
    /// Everything it may take.
    pub area: Rect,
    /// The video, at rest.
    pub video: Rect,
    /// The picture inside it, at rest.
    pub picture: Rect,
    /// The crop on the picture, if there is one: dragged to move it while
    /// the export panel is open.
    pub crop: Option<Rect>,
    /// Close.
    pub close: Rect,
    /// Play or pause.
    pub play: Rect,
    /// What is heard silenced or back, then how loud.
    pub listen_mute: Rect,
    /// How loud the clip is heard: a slider.
    pub listen: Rect,
    /// The timeline, where a click puts the playhead: the filmstrip lane,
    /// then a waveform lane per audio track.
    pub scrub: Rect,
    /// The filmstrip lane.
    pub film: Rect,
    /// The time ruler over the lanes, with the editor: part of the
    /// scrub.
    pub ruler: Rect,
    /// The selected piece's trim handles, where the hand takes them: its head
    /// (`false`) and its tail (`true`), on the film.
    pub trims: Vec<(bool, Rect)>,
    /// Each audio track's waveform lane.
    pub lanes: Vec<Rect>,
    /// Undo, redo, razor, marker and snapping.
    pub tools: Vec<(Tool, Rect)>,
    /// Playback speed.
    pub speed: Rect,
    /// The clip full screen, or out of it: the row's last.
    pub full: Rect,
    /// The timeline's glass handle under the stage: the transport, then
    /// each lane with its head.
    pub handle: Rect,
    /// The export button in the head row: the view's one primary
    /// action; it opens the export panel.
    pub export_button: Rect,
    /// The share button before it: it opens the share panel.
    pub share: Rect,
    /// The share panel under it, placed open, with the editor.
    pub panel: Option<ExportPanel>,
    /// The panel is open: its controls take the keyboard, and a press anywhere
    /// else closes it.
    pub panel_open: bool,
    /// The export page, placed open, with the editor.
    pub page: Option<PageLayout>,
    /// The page is open: the picture is on its stage, and its controls are the
    /// view's.
    pub page_open: bool,
    /// The video where the editor has it, at rest: while the page is open `video`
    /// is the page's.
    pub rest_video: Rect,
    /// The title.
    pub title: Rect,
    /// Star.
    pub star: Rect,
    /// Delete.
    pub trash: Rect,
    /// Each tag, and the add-a-tag control after them.
    pub tags: Vec<(usize, Rect)>,
    /// The tag being typed, a chip after the others.
    pub tag_draft: Option<Rect>,
    /// The shape or size being typed, in glass over Smart Scale.
    pub shape_draft: Option<Rect>,
    /// Add a tag.
    pub add_tag: Rect,
    /// Each audio track: its lane's head, with mute, solo and volume.
    pub tracks: Vec<TrackSpot>,
    /// The selected piece's speed and pitch, at the film lane's head.
    pub piece: Option<PieceSpot>,
    /// The titles' lane over the filmstrip, with the editor.
    pub titles_lane: Rect,
    /// Each title's stretch on it, by its place among the titles.
    pub title_bars: Vec<(usize, Rect)>,
    /// The selected title's words smaller and bigger, at the lane's head.
    pub title_size: Option<(Rect, Rect)>,
    /// The titles the picture shows, where their words are on it.
    pub title_boxes: Vec<(usize, Rect)>,
    /// The transitions' knobs on the film's lower edge.
    pub knobs: Vec<(Knob, Rect)>,
    /// The open transition's menu.
    pub transition: Option<TransitionMenu>,
}

/// The share panel, placed open: where the render goes, the
/// picture's shape, the webcam's pictures when there are some, and export; once a
/// render is made, what can be done with it. Top to bottom, as they are chosen.
/// The export page lays the same out on its own, with how the render is made.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ExportPanel {
    /// Its glass.
    pub rect: Rect,
    /// Each destination by its number (0 a file, `n + 1` the `n`th
    /// preset): in the panel a tile with its name under it, each preset; on the
    /// page a file's first.
    pub tiles: Vec<(usize, Rect)>,
    /// The page's formats: a segmented row.
    pub formats: Vec<(Option<Codec>, Rect)>,
    /// The page's picture sizes: a segmented row.
    pub sizes: Vec<(u32, Rect)>,
    /// The page's frame rates: a segmented row.
    pub rates: Vec<(u32, Rect)>,
    /// The page's quality slider, where no cap sets the bitrate.
    pub quality: Option<Rect>,
    /// The page's settings' names, each at the head of its row.
    pub labels: Vec<(&'static str, Rect)>,
    /// The page's last settings' names, those of how the picture is encoded: placed
    /// whether or not they matter now, so the ones that go can fade where they were.
    pub outs: Vec<(&'static str, Rect)>,
    /// How many of `outs` matter for what is chosen: the first so many.
    pub outs_shown: usize,
    /// The chosen destination's size caps, when it offers more than one:
    /// a segmented row, each with its MB.
    pub caps: Vec<(f64, Rect)>,
    /// What it makes of the edits, in numbers: a line under its caps.
    pub makes: Rect,
    /// The picture's shapes: the whole picture, then each crop shape.
    pub shapes: Vec<(Option<Aspect>, Rect)>,
    /// The clip's or its webcam file's pictures, when it has one: a row.
    pub webcam: Option<Rect>,
    /// Render there, or stop the render.
    pub export: Rect,
    /// Copy, reveal and send the last render, once there is one.
    pub copy: Option<Rect>,
    /// Reveal it.
    pub reveal: Option<Rect>,
    /// Send it, when a webhook is stored.
    pub send: Option<Rect>,
}

/// The export page, placed open, in place of the editor: back and the
/// clip's title across its head; the picture as it will be made, as large as fits,
/// with play under it; and one panel at the right for the rest: where the render
/// goes, how it is made, and export at its foot.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct PageLayout {
    /// Back to the editor.
    pub back: Rect,
    /// The clip's title, beside it.
    pub title: Rect,
    /// The video on the page's stage.
    pub video: Rect,
    /// The picture inside it.
    pub picture: Rect,
    /// Play or pause, under the picture.
    pub play: Rect,
    /// Where the playhead is, beside it.
    pub time: Rect,
    /// Its panel: the destinations, the settings, export and what was made.
    pub panel: ExportPanel,
}

impl PageLayout {
    /// Its controls in keyboard order: back, then as they read.
    pub fn targets(&self) -> Vec<(Rect, Target)> {
        let mut out = vec![(self.back, Target::ExportPage)];
        let mut panel = self.panel.targets();
        panel.sort_by(|a, b| a.0.y.total_cmp(&b.0.y));
        out.extend(panel);
        out.push((self.play, Target::PlayPause));
        out
    }
}

impl PlayerLayout {
    /// The open clip's controls in keyboard order, with their rects. An open
    /// export page has the view's; an open share panel keeps the
    /// keyboard: its button, then its controls.
    pub fn targets(&self) -> Vec<(Rect, Target)> {
        if let (true, Some(page)) = (self.page_open, &self.page) {
            return page.targets();
        }
        if let (true, Some(panel)) = (self.panel_open, &self.panel) {
            let mut out = vec![(self.share, Target::ExportPanel)];
            out.extend(panel.targets());
            return out;
        }
        if self.theatre.is_some() {
            return vec![
                (self.play, Target::PlayPause),
                (self.listen_mute, Target::ListenMute),
                (self.listen, Target::Listen(0.0)),
                (self.speed, Target::Speed),
                (self.full, Target::FullScreen),
            ];
        }
        // The head, then the handle: as they read, top to bottom.
        let mut out = vec![(self.title, Target::Title), (self.star, Target::ClipStar)];
        for (i, r) in &self.tags {
            out.push((*r, Target::Tag(*i)));
        }
        if let Some(r) = self.tag_draft {
            out.push((r, Target::TagDraft));
        }
        out.push((self.add_tag, Target::AddTag));
        out.push((self.trash, Target::ClipTrash));
        if self.panel.is_some() {
            out.push((self.share, Target::ExportPanel));
            out.push((self.export_button, Target::ExportPage));
        }
        out.push((self.close, Target::PlayerClose));
        out.push((self.play, Target::PlayPause));
        out.push((self.listen_mute, Target::ListenMute));
        out.push((self.listen, Target::Listen(0.0)));
        for (tool, r) in &self.tools {
            out.push((*r, Target::Tool(*tool)));
        }
        out.push((self.speed, Target::Speed));
        out.push((self.full, Target::FullScreen));
        if let Some(piece) = &self.piece {
            out.push((piece.slower, Target::PieceSpeed(false)));
            out.push((piece.speed, Target::PieceSpeedReset));
            out.push((piece.faster, Target::PieceSpeed(true)));
            out.push((piece.pitch, Target::PiecePitch));
        }
        if let Some((smaller, bigger)) = self.title_size {
            out.push((smaller, Target::TitleSize(false)));
            out.push((bigger, Target::TitleSize(true)));
        }
        out.push((self.scrub, Target::Scrub(0.0)));
        for (i, r) in &self.title_bars {
            out.push((*r, Target::TitleBar(*i)));
        }
        for (tail, r) in &self.trims {
            out.push((*r, Target::Trim(*tail)));
        }
        for (knob, r) in &self.knobs {
            out.push((*r, Target::Transition(*knob)));
        }
        for (i, t) in self.tracks.iter().enumerate() {
            if t.row.w <= 0.0 {
                continue; // a derived mix: not shown
            }
            out.push((t.mute, Target::Mute(i)));
            out.push((t.solo, Target::Solo(i)));
            out.push((t.volume, Target::Volume(i, 0.0)));
        }
        if let Some(r) = self.shape_draft {
            out.push((r, Target::ShapeDraft));
        }
        // The open transition's menu, over all of it.
        if let Some(m) = &self.transition {
            out.extend(m.targets());
        }
        out
    }
}

/// What an open clip's control is drawn with, so the keyboard's ring round it
/// rides that: comes, goes, grows and slides with it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Holder {
    /// The player's own: its head, its transport and its lanes' heads, which
    /// come in once the picture has landed.
    Player,
    /// The timeline's handle, which grows out from under the picture.
    Handle,
    /// The export panel's tiles.
    Tiles,
    /// The export panel's caps row, which comes and goes.
    Caps,
    /// The export panel's rows under its caps, which slide as they come and go.
    Below,
    /// The export panel's row for what was made.
    Made,
    /// A transition's menu.
    Menu,
}

impl Holder {
    /// What `target` is drawn with.
    pub(crate) fn of(target: Target) -> Self {
        match target {
            Target::Scrub(_) | Target::TitleBar(_) | Target::Trim(_) | Target::Transition(_) => {
                Self::Handle
            }
            Target::RenderTo(_) => Self::Tiles,
            Target::Cap(_) => Self::Caps,
            Target::Aspect(_) | Target::Uncrop | Target::Webcam | Target::Export => Self::Below,
            Target::Copy | Target::Reveal | Target::Send => Self::Made,
            Target::TransitionBlend(_) | Target::TransitionLength(_) => Self::Menu,
            _ => Self::Player,
        }
    }
}

/// The corner of the keyboard's ring round an open clip's control at `r`,
/// following the control's own: the export buttons are pills, the tiles rounder.
pub(crate) fn ring_round(target: Target, r: Rect, tokens: &Tokens) -> f64 {
    match target {
        Target::ExportPanel | Target::Export => r.h / 2.0,
        Target::RenderTo(_) => tokens.shape.radius_md,
        _ => tokens.shape.radius_sm,
    }
}

/// The keyboard's ring round the open clip's control it is on, when
/// that control is drawn with `holder`: drawn there, with it, `placed` where it is
/// drawn. `controls` gives them, asked for only when the keyboard is
/// among them. None while a field is typed in: it shows its own caret.
pub(crate) fn player_ring(
    p: &mut Painter<'_>,
    app: &App,
    holder: Holder,
    controls: impl FnOnce() -> Vec<(Rect, Target)>,
    placed: impl Fn(Rect) -> Rect,
) {
    let Some(focus) = app
        .focus
        .filter(|f| app.clips.field.is_none() && Holder::of(*f) == holder)
    else {
        return;
    };
    if let Some((r, target)) = controls().into_iter().find(|(_, t)| t.same(focus)) {
        let r = placed(r);
        p.focus_ring(r, ring_round(target, r, p.tokens));
    }
}

impl TransitionMenu {
    /// Its controls in keyboard order: each blend, then shorter and longer.
    pub fn targets(&self) -> Vec<(Rect, Target)> {
        let mut out: Vec<(Rect, Target)> = self
            .blends
            .iter()
            .map(|(blend, r)| (*r, Target::TransitionBlend(*blend)))
            .collect();
        out.push((self.shorter, Target::TransitionLength(false)));
        out.push((self.longer, Target::TransitionLength(true)));
        out
    }
}

impl ExportPanel {
    /// Its controls, in keyboard order, with their rects.
    pub fn targets(&self) -> Vec<(Rect, Target)> {
        let mut out: Vec<(Rect, Target)> = self
            .tiles
            .iter()
            .map(|(n, r)| (*r, Target::RenderTo(*n)))
            .collect();
        out.extend(
            self.formats
                .iter()
                .map(|(c, r)| (*r, Target::OutFormat(*c))),
        );
        if self.outs_shown > 0 {
            out.extend(self.sizes.iter().map(|(v, r)| (*r, Target::OutSize(*v))));
        }
        if self.outs_shown > 1 {
            out.extend(self.rates.iter().map(|(v, r)| (*r, Target::OutRate(*v))));
        }
        if self.outs_shown > 2 {
            out.extend(self.quality.map(|r| (r, Target::OutQuality(0.0))));
        }
        for (i, (_, r)) in self.caps.iter().enumerate() {
            out.push((*r, Target::Cap(i)));
        }
        for (shape, r) in &self.shapes {
            let target = shape.map_or(Target::Uncrop, Target::Aspect);
            out.push((*r, target));
        }
        if let Some(r) = self.webcam {
            out.push((r, Target::Webcam));
        }
        out.push((self.export, Target::Export));
        for (r, target) in [
            (self.copy, Target::Copy),
            (self.reveal, Target::Reveal),
            (self.send, Target::Send),
        ] {
            if let Some(r) = r {
                out.push((r, target));
            }
        }
        out
    }
}

/// A transition's menu, placed: its glass, a row per blend, and the
/// length row (shorter, the length, longer).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct TransitionMenu {
    /// Its glass.
    pub rect: Rect,
    /// Each blend it offers, in order.
    pub blends: Vec<(Blend, Rect)>,
    /// A step shorter.
    pub shorter: Rect,
    /// The length.
    pub length: Rect,
    /// A step longer.
    pub longer: Rect,
}

/// A transition's length as every other is said: 0.25 s, 0.5 s, 1 s.
pub fn length_seconds(us: u64) -> String {
    let ms = us / 1000;
    let (whole, part) = (ms / 1000, ms % 1000);
    let digits = if part == 0 {
        String::new()
    } else {
        format!(".{}", format!("{part:03}").trim_end_matches('0'))
    };
    format!("{whole}{digits} {}", strings::SECONDS)
}

/// The selected piece's controls, at the film lane's head: slower, its
/// speed (pressed: back to recorded speed), faster, and whether its sound keeps
/// its pitch.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct PieceSpot {
    /// A step slower.
    pub slower: Rect,
    /// Its speed.
    pub speed: Rect,
    /// A step faster.
    pub faster: Rect,
    /// Keep the pitch.
    pub pitch: Rect,
}

/// A speed in percent as people say it: 0.25×, 1×, 1.5×.
pub fn speed_text(pct: u64) -> String {
    let (whole, part) = (pct / 100, pct % 100);
    let digits = if part == 0 {
        String::new()
    } else if part % 10 == 0 {
        format!(".{}", part / 10)
    } else {
        format!(".{part:02}")
    };
    format!("{whole}{digits}{}", strings::TIMES)
}

/// An audio track's controls, at its lane's head.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct TrackSpot {
    /// The head: its glyph and name, then the controls.
    pub row: Rect,
    /// Mute.
    pub mute: Rect,
    /// Solo.
    pub solo: Rect,
    /// Volume slider.
    pub volume: Rect,
}

/// Where everything on the Clips tab is.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ClipsLayout {
    /// The search field.
    pub search: Rect,
    /// The way out of a review, while one is on.
    pub review: Option<Rect>,
    /// Clips and exports.
    pub kinds: [(Kind, Rect); 2],
    /// Starred only.
    pub starred: Rect,
    /// The library's arrangement: the sort control.
    pub arrange: Rect,
    /// Its popover, while any of it shows.
    pub arranger: Option<ArrangeLayout>,
    /// The scrolling list.
    pub list: Rect,
    /// Its soft top edge: what scrolls up under the toolbar fades out.
    pub edge: Edge,
    /// The list's whole height.
    pub content: f64,
    /// The selected card and its caption, where they are in the list, in view or
    /// not.
    pub chosen: Option<Rect>,
    /// Where a card shows whole: below a game's name kept at the top and its fade,
    /// above the list's foot.
    pub clear: (f64, f64),
    /// Cards per row.
    pub columns: usize,
    /// Headers on screen, each with how much of it shows (pushed out, it fades).
    pub headings: Vec<(Heading, Rect, f64)>,
    /// Each game's soft edge: its clips pass under its heading, kept
    /// under the toolbar, fading out toward it.
    pub bands: Vec<Edge>,
    /// Cards on screen.
    pub spots: Vec<Spot>,
    /// The lens of the card under the pointer, else the selected one's, while it
    /// is on screen and no clip is open.
    pub lens: Option<CardLens>,
    /// The caption a card's title is being typed in.
    pub naming: Option<Rect>,
    /// The undo toast.
    pub toast: Rect,
    /// Its undo button.
    pub undo: Rect,
    /// The player, when a clip is open.
    pub player: Option<PlayerLayout>,
    /// The clip on its way out: drawn over the library, which has the hand already.
    pub leaving: Option<PlayerLayout>,
}

impl ClipsLayout {
    /// The card of entry `i` on screen, if it is.
    pub fn spot(&self, i: usize) -> Option<&Spot> {
        self.spots.iter().find(|s| s.entry == i)
    }

    /// How far the list can scroll.
    pub fn max_scroll(&self) -> f64 {
        (self.content - self.list.h).max(0.0)
    }

    /// The scroll from `scroll` that shows the selected card whole, by as little
    /// as it takes (in a view too short for it, its top); `None` when it already
    /// shows, or none is selected.
    pub fn reveal(&self, scroll: f64) -> Option<f64> {
        let r = self.chosen?;
        crate::coast::into_view((r.y, r.h), self.clear, scroll, scroll, self.max_scroll())
    }

    /// The timeline's place under `x`, 0 to 1 across what is in view.
    pub fn scrub_value(&self, x: f64) -> f32 {
        self.player.as_ref().map_or(0.0, |p| {
            ((x - p.film.x) / p.film.w.max(1.0)).clamp(0.0, 1.0) as f32
        })
    }

    /// The listening slider's place under `x`, 0 to 1.
    pub fn listen_value(&self, x: f64) -> f32 {
        self.player.as_ref().map_or(0.0, |p| {
            ((x - p.listen.x) / p.listen.w.max(1.0)).clamp(0.0, 1.0) as f32
        })
    }

    /// The full screen's place along the clip under `x`, 0 to 1.
    pub fn seek_value(&self, x: f64) -> f32 {
        self.player
            .as_ref()
            .and_then(|p| p.theatre)
            .map_or(0.0, |r| ((x - r.x) / r.w.max(1.0)).clamp(0.0, 1.0) as f32)
    }

    /// The export page's quality slider's place under `x`, 0 to 1.
    pub fn quality_value(&self, x: f64) -> f32 {
        self.player
            .as_ref()
            .and_then(|p| p.page.as_ref())
            .and_then(|g| g.panel.quality)
            .map_or(0.0, |r| ((x - r.x) / r.w.max(1.0)).clamp(0.0, 1.0) as f32)
    }

    /// A track volume slider's place under `x`, 0 to 1.
    pub fn volume_value(&self, track: usize, x: f64) -> f32 {
        self.player
            .as_ref()
            .and_then(|p| p.tracks.get(track))
            .map_or(0.0, |t| {
                ((x - t.volume.x) / t.volume.w.max(1.0)).clamp(0.0, 1.0) as f32
            })
    }

    /// Where each target takes the pointer: as [`Self::targets`], with a card's
    /// lens's glass taking a press where it covers the cards.
    pub fn regions(&self, clips: &Clips) -> Vec<(Rect, Target)> {
        let mut out = Vec::new();
        // The export page takes the view: its glass takes a press its
        // controls do not; the crop on its picture is moved there.
        if let Some(p) = self.player.as_ref().filter(|p| p.page_open)
            && let Some(page) = &p.page
        {
            out.push((p.area, Target::None));
            out.extend(p.crop.map(|_| (p.picture, Target::Crop)));
            out.extend(page.targets());
            return out;
        }
        if let Some(p) = &self.player {
            // The titles' words on the picture take the pointer.
            for (i, r) in &p.title_boxes {
                out.push((*r, Target::TitleBox(*i)));
            }
        }
        // Full screen, the arrows step the clip already, so its place along it is the
        // hand's alone.
        if let Some(r) = self.player.as_ref().and_then(|p| p.theatre) {
            out.push((r, Target::Seek(0.0)));
        }
        out.extend(self.targets(clips));
        // The open transition menu's glass takes a press its entries do not.
        if let Some(m) = self.player.as_ref().and_then(|p| p.transition.as_ref()) {
            out.push((m.rect, Target::None));
            out.extend(m.targets());
        }
        if self.player.is_none()
            && let Some(lens) = &self.lens
        {
            out.push((lens.rect, Target::None));
            out.extend(lens.buttons());
        }
        out
    }

    /// Every target, in keyboard order, with its rect.
    pub fn targets(&self, clips: &Clips) -> Vec<(Rect, Target)> {
        if let Some(p) = &self.player {
            return p.targets();
        }
        let mut out = vec![(self.search, Target::Search)];
        for (kind, r) in &self.kinds {
            out.push((*r, Target::Kind(*kind)));
        }
        out.push((self.starred, Target::Starred));
        out.push((self.arrange, Target::Sort));
        out.extend(self.review.map(|r| (r, Target::ReviewEnd)));
        // A card fading out under its game's name takes the pointer only below
        // where it starts to fade, and never above the list's top: the
        // name and the toolbar keep it above.
        let top = |group: usize| {
            self.bands
                .get(group)
                .filter(|b| b.strength > 0.0)
                .map_or(self.list.y, |b| b.top.max(self.list.y))
        };
        let shows = |r: Rect, group: usize| {
            let y = r.y.max(top(group));
            (r.y + r.h > y).then(|| Rect::new(r.x, y, r.w, r.y + r.h - y))
        };
        for spot in &self.spots {
            let r = shows(spot.whole(), spot.group);
            out.extend(r.map(|r| (r, Target::Card(spot.entry))));
        }
        if let Some(lens) = &self.lens {
            let group = self
                .spots
                .iter()
                .find(|s| s.entry == lens.entry)
                .map_or(0, |s| s.group);
            let top = top(group);
            out.extend(lens.buttons().into_iter().filter(|(r, _)| r.y >= top));
        }
        // The title typed on its card takes a press there, not the card, as far as the
        // card would.
        let named = self.naming.and_then(|r| {
            let spot = self.spots.iter().find(|s| s.caption == r)?;
            shows(r, spot.group)
        });
        out.extend(named.map(|r| (r, Target::Title)));
        if clips.toast.is_some() {
            out.push((self.undo, Target::Undo));
        }
        out
    }
}

/// The Clips tab's layout in the window's `content`.
pub fn layout(app: &App, content: Rect, tokens: &Tokens) -> ClipsLayout {
    let clips = &app.clips;
    let c = content;
    let t = &tokens.layout;
    let s = &tokens.space;
    let ty = &tokens.type_;
    let (top, right, bottom) = (c.y, c.x + c.w, c.y + c.h);
    let left = c.x + s.xl;
    let mut l = ClipsLayout::default();

    // Toolbar: at the right, the search (it grows the Island into the library's
    // search), the filters, and the arrangement at the far right, each
    // a group of its own.
    let y = top + s.md;
    l.arrange = Rect::new(right - s.xl - t.row, y, t.row, t.row);
    l.starred = Rect::new(l.arrange.x - s.md - t.row, y, t.row, t.row);
    l.kinds[1] = (
        Kind::Export,
        Rect::new(l.starred.x - s.md - t.row, y, t.row, t.row),
    );
    l.kinds[0] = (
        Kind::Clip,
        Rect::new(l.kinds[1].1.x - s.xs - t.row, y, t.row, t.row),
    );
    l.search = Rect::new(l.kinds[0].1.x - s.md - t.row, y, t.row, t.row);
    // Under review, the way out of it leads the row, lit as a filter that is on is.
    l.review = (clips.reviewing()).then(|| Rect::new(l.search.x - s.md - t.row, y, t.row, t.row));
    let list_top = y + t.row + s.md;
    l.list = Rect::new(c.x, list_top, c.w, (bottom - list_top).max(0.0));
    // What scrolls up under the toolbar fades out toward it: gone at
    // the toolbar's foot, whole `edge` below it. The edge comes in as the list's
    // first line rises to the foot, so at rest nothing is faded and nothing ever
    // shows over the toolbar.
    let foot = y + t.row;
    let rest = list_top + s.sm - foot;
    l.edge = Edge {
        top: foot,
        bottom: foot + t.edge,
        strength: (clips.scroll / rest).clamp(0.0, 1.0),
    };

    // The list: each game under its name, its clips newest first in one grid of
    // cards as wide as the row allows, each with when it was taken under it. Only
    // what is in view is kept.
    let least = if clips.reviewing() {
        t.card_review
    } else {
        t.card
    };
    let usable = (c.w - 2.0 * s.xl).max(least);
    let gap = s.lg;
    let columns = (((usable + gap) / (least + gap)).floor() as usize).max(1);
    let card_w = (usable - (columns - 1) as f64 * gap) / columns as f64;
    let card_h = card_w * 9.0 / 16.0;
    let caption_h = ty.body * ty.line;
    let pitch = card_h + s.sm + caption_h + s.xl;
    l.columns = columns;
    let view_top = l.edge.top;
    let view_bottom = l.list.y + l.list.h;
    let mut y = l.list.y + s.sm - clips.scroll;
    let visible = |y0: f64, hh: f64| y0 + hh >= view_top && y0 <= view_bottom;
    let (today, yesterday) = (&clips.today.0, &clips.today.1);
    let hh = ty.heading * ty.line + s.md;
    // The arrangement, made again only when what it reads changed;
    // each game by the name shown for it.
    let sections = clips.sections_named(crate::clips::Names {
        revision: app.games.revision(),
        name: &|entry| game_name(app, entry),
    });
    // Grouped, each section stands under its game's name; not grouped, the one
    // grid starts where the list does.
    let named = clips.prefs.by_game;
    let selected = clips
        .selected
        .as_ref()
        .and_then(|id| clips.index.entries.iter().position(|e| &e.id == id));
    // Each section's heading's place in the flow of the list.
    let mut naturals: Vec<(usize, f64)> = Vec::with_capacity(sections.len());
    for (g, section) in sections.iter().enumerate() {
        if named {
            if g > 0 {
                y += s.sm;
            }
            naturals.push((g, y));
            y += hh;
        }
        for (k, &entry) in section.entries.iter().enumerate() {
            let (row, col) = (k / columns, k % columns);
            let cy = y + row as f64 * pitch;
            let x = left + col as f64 * (card_w + gap);
            if selected == Some(entry) {
                l.chosen = Some(Rect::new(x, cy, card_w, card_h + s.sm + caption_h));
            }
            if visible(cy, pitch) {
                let rect = Rect::new(x, cy, card_w, card_h);
                let caption = Rect::new(rect.x, rect.y + card_h + s.sm, card_w, caption_h);
                let when = clips
                    .index
                    .entries
                    .get(entry)
                    .map(|e| when(&e.started_local, today, yesterday))
                    .unwrap_or_default();
                l.spots.push(Spot {
                    entry,
                    group: g,
                    rect,
                    caption,
                    when,
                });
            }
        }
        y += section.entries.len().div_ceil(columns) as f64 * pitch;
    }
    // Space keeps its place: a game's name stays where the list starts
    // while its clips pass under it, fading out toward it, and the next game's
    // name pushes it up and out, fading. Each game's clips fade under their own
    // name, so the band comes in only as that name reaches its place and nothing
    // jumps when the next one takes over. Tied to the scroll, not to time.
    let stick = l.list.y + s.sm;
    let name_h = hh - s.md;
    l.clear = if named {
        (stick + name_h + t.edge, l.list.y + l.list.h - s.sm)
    } else {
        (l.edge.bottom, l.list.y + l.list.h - s.sm)
    };
    for (n, &(g, natural)) in naturals.iter().enumerate() {
        let next = naturals.get(n + 1).map_or(f64::INFINITY, |n| n.1);
        let at = natural.max(stick).min(next - s.sm - hh);
        let shows = (1.0 - (stick - at) / hh).clamp(0.0, 1.0);
        let top = (at + name_h).max(foot);
        l.bands.push(Edge {
            top,
            bottom: top + t.edge,
            strength: ((stick - natural) / s.md).clamp(0.0, 1.0),
        });
        if shows > 0.0 && visible(at, name_h) {
            let section = &sections[g];
            l.headings.push((
                Heading::Game(section.name.clone()),
                Rect::new(left, at, usable, name_h),
                shows,
            ));
        }
    }
    l.content = y + clips.scroll - l.list.y;
    // The hand's card, else the one the keys chose.
    if clips.showing().is_none()
        && let Some(id) = clips
            .lensed
            .as_ref()
            .or(clips.selected.as_ref().filter(|_| clips.keyed))
        && let Some(spot) = l.spots.iter().find(|s| {
            clips
                .index
                .entries
                .get(s.entry)
                .is_some_and(|e| e.id == *id)
        })
    {
        let entry = clips.index.entries.get(spot.entry);
        let export = entry.is_some_and(|e| e.kind == Kind::Export);
        l.lens = Some(card_lens_layout(spot, export, clips.reviewing(), tokens));
    }
    if clips.showing().is_none()
        && clips.field == Some(Field::Title)
        && let Some(i) = clips
            .titled()
            .and_then(|id| clips.index.entries.iter().position(|e| e.id == id))
    {
        l.naming = l.spot(i).map(|spot| spot.caption);
    }

    // The undo toast, bottom center.
    let tw = t.row * 5.0;
    l.toast = Rect::new(
        c.x + (c.w - tw) / 2.0,
        bottom - s.xl - t.row * 1.25,
        tw,
        t.row * 1.25,
    );
    let us = t.row;
    l.undo = Rect::new(
        l.toast.x + l.toast.w - s.sm - us,
        l.toast.y + (l.toast.h - us) / 2.0,
        us,
        us,
    );

    if let Some(opened) = &clips.opened {
        let player = Some(player_layout(app, opened, content, tokens));
        if opened.closing.is_none() {
            l.player = player;
        } else {
            l.leaving = player;
        }
    }
    // A handful of lines, laid out whether or not any of it shows: the view
    // draws what its fade leaves.
    l.arranger = Some(arrange_layout(&clips.prefs, l.arrange, tokens));
    l
}

/// The arrangement popover's place.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ArrangeLayout {
    /// Its glass, under the sort control, its right edge on the control's.
    pub rect: Rect,
    /// Each line, in the order of `arrange::choices`.
    pub rows: Vec<Rect>,
    /// Where a hairline parts one kind of choice from the next.
    pub rules: Vec<Rect>,
}

/// The popover for `prefs` under the sort control at `under`: the grouping, then
/// (grouped) the games' orders, then the clips', each kind parted by a hairline.
pub fn arrange_layout(
    prefs: &glint_core::config::Library,
    under: Rect,
    tokens: &Tokens,
) -> ArrangeLayout {
    use crate::arrange::{Choice, choices};
    let (t, s) = (&tokens.layout, &tokens.space);
    let list = choices(prefs);
    let w = t.menu;
    let pad = s.xs;
    let x = under.x + under.w - w;
    let mut y = under.y + under.h + s.sm + pad;
    let mut rows = Vec::with_capacity(list.len());
    let mut rules = Vec::new();
    let kind = |c: &Choice| std::mem::discriminant(c);
    for (i, choice) in list.iter().enumerate() {
        if i > 0 && kind(&list[i - 1]) != kind(choice) {
            rules.push(Rect::new(
                x + s.md,
                y + s.xs - t.hairline / 2.0,
                w - 2.0 * s.md,
                t.hairline,
            ));
            y += s.sm;
        }
        rows.push(Rect::new(x + pad, y, w - 2.0 * pad, t.row));
        y += t.row;
    }
    let top = under.y + under.h + s.sm;
    ArrangeLayout {
        rect: Rect::new(x, top, w, y + pad - top),
        rows,
        rules,
    }
}

/// The selected card's lens: four beads of glass in
/// the picture's top right corner, inside the card, clear of the star at its left
/// and the length at its foot. Star, rename and share sit together, `space.sm`
/// apart, so each reaches the hit size without overlapping the next;
/// delete stands twice as far apart, so a hand going for the others never lands
/// on it.
fn card_lens_layout(spot: &Spot, export: bool, review: bool, tokens: &Tokens) -> CardLens {
    let (t, s) = (&tokens.layout, &tokens.space);
    let card = spot.rect;
    let b = t.bead;
    let (gap, apart) = (s.sm, s.lg);
    let w = 4.0 * b + 2.0 * gap + apart;
    let rect = Rect::new(card.x + card.w - s.sm - w, card.y + s.sm, w, b);
    let bead = |x: f64| Rect::new(rect.x + x, rect.y, b, b);
    CardLens {
        entry: spot.entry,
        export,
        review,
        rect,
        star: bead(0.0),
        rename: bead(b + gap),
        share: bead(2.0 * (b + gap)),
        trash: bead(3.0 * b + 2.0 * gap + apart),
    }
}

/// The open clip full screen: the picture as large as fits `whole`, and its controls
/// on a bar of glass over its foot: play, what is heard and the time at the left, its
/// place along the clip between, the speed and the way back at the right.
fn theatre_layout(app: &App, opened: &Opened, whole: Rect, tokens: &Tokens) -> PlayerLayout {
    let (t, s) = (&tokens.layout, &tokens.space);
    let (vw, vh) = fit_in((whole.w, whole.h), picture_shape(app, opened));
    let (x, y) = whole.center();
    let video = Rect::centered(x, y, vw, vh);
    let h = t.row + 2.0 * s.sm;
    let handle = Rect::new(
        whole.x + t.gutter,
        whole.y + whole.h - t.gutter - h,
        (whole.w - 2.0 * t.gutter).max(t.row),
        h,
    );
    let bar = handle.y + s.sm;
    let at = |x: f64, w: f64| Rect::new(x, bar, w, t.row);
    let play = at(handle.x + t.inset, t.row);
    let listen_mute = at(play.x + play.w + s.xs, t.row);
    let listen = at(
        listen_mute.x + listen_mute.w + s.xs + t.handle,
        t.row * 3.0 - 2.0 * t.handle,
    );
    let full = at(handle.x + handle.w - t.inset - t.row, t.row);
    let speed = at(full.x - s.xs - t.row * 1.5, t.row * 1.5);
    // After the time's room, an hour's figures wide.
    let from = listen.x + listen.w + t.handle + s.md + t.row * 4.0;
    let seek = at(from, (speed.x - s.lg - from).max(t.row));
    PlayerLayout {
        area: whole,
        theatre: Some(seek),
        handle,
        play,
        listen_mute,
        listen,
        speed,
        full,
        video,
        picture: video,
        rest_video: video,
        ..PlayerLayout::default()
    }
}

/// The largest size of shape `aspect` within `room`.
fn fit_in(room: (f64, f64), aspect: f64) -> (f64, f64) {
    if room.0 / room.1.max(1.0) > aspect {
        (room.1 * aspect, room.1)
    } else {
        (room.0, room.0 / aspect)
    }
}

/// The shape of what the open clip shows, its width by its height: the clip's or its
/// webcam file's.
fn picture_shape(app: &App, opened: &Opened) -> f64 {
    app.editor
        .as_ref()
        .map(Editor::shape)
        .unwrap_or_else(|| {
            let (w, h) = app.clips.entry(&opened.id).map(|e| (e.width, e.height))?;
            (w > 0 && h > 0).then(|| f64::from(w) / f64::from(h))
        })
        .unwrap_or(16.0 / 9.0)
}

/// The open clip on its stage: the picture at its own shape
/// and its head row on it (the title, the tags, the star, delete; export and close
/// at the right), lined up with its edges, the two in the middle of what
/// the timeline's glass handle leaves; the handle across the foot. Everything keeps
/// the window's gutter, and the handle's content its inset.
fn player_layout(app: &App, opened: &Opened, content: Rect, tokens: &Tokens) -> PlayerLayout {
    if app.bare() {
        return theatre_layout(app, opened, content, tokens);
    }
    let c = content;
    let t = &tokens.layout;
    let s = &tokens.space;
    let top = c.y + s.md;
    let bottom = c.y + c.h - t.gutter;
    let (x0, w) = (c.x + t.gutter, (c.w - 2.0 * t.gutter).max(t.row));
    let right = x0 + w;
    let mut p = PlayerLayout {
        area: Rect::new(x0, top, w, (bottom - top).max(0.0)),
        ..PlayerLayout::default()
    };
    let entry = app.clips.entry(&opened.id);
    let tracks = entry.map(|e| e.tracks.len()).unwrap_or(0);
    // A derived mix repeats the tracks after it: no lane, no head.
    let shown = |i: usize| {
        entry
            .and_then(|e| e.tracks.get(i))
            .is_none_or(|t| !t.derived)
    };
    let visible = (0..tracks).filter(|i| shown(*i)).count();

    // The handle: the transport bar, then the lanes, each with its head: with the
    // editor, the time ruler over them and the titles' lane first, over the
    // picture's as titles are over it; the sound's lanes stand apart from the
    // picture's. Its content keeps the inset from its sides; above and
    // below, a row's room goes to the picture (s.md), as a short window needs it.
    let pad = t.inset;
    let pad_y = s.md;
    let editing = app.editor.is_some();
    let (bar_gap, ruler_h, titles_h, split) = if editing {
        (s.xs, t.ruler, t.lane + s.xs, s.sm)
    } else {
        (s.sm, 0.0, 0.0, s.xs)
    };
    let gaps = if visible > 0 {
        split + (visible - 1) as f64 * s.xs
    } else {
        0.0
    };
    let fixed = 2.0 * pad_y + t.row + bar_gap + ruler_h + titles_h + t.film + gaps;
    // The sound's lanes take what room the page leaves them, up to their roomy
    // height, while the picture keeps the larger part.
    let lane = if editing && visible > 0 {
        ((c.h * t.timeline_share - fixed) / visible as f64).clamp(t.lane, t.lane_room)
    } else {
        t.lane
    };
    let lanes_h = ruler_h + titles_h + t.film + gaps + visible as f64 * lane;
    let handle_h = 2.0 * pad_y + t.row + bar_gap + lanes_h;
    p.handle = Rect::new(x0, (bottom - handle_h).max(top), w, handle_h);
    let bar = p.handle.y + pad_y;
    let inner_right = right - pad;
    p.play = Rect::new(p.handle.x + pad, bar, t.row, t.row);
    // What is heard, after play: a speaker and a slider as long as a track's.
    p.listen_mute = Rect::new(p.play.x + p.play.w + s.xs, bar, t.row, t.row);
    let listen_x = p.listen_mute.x + p.listen_mute.w + s.xs;
    p.listen = Rect::new(
        listen_x + t.handle,
        bar,
        t.row * 3.0 - 2.0 * t.handle,
        t.row,
    );
    p.full = Rect::new(inner_right - t.row, bar, t.row, t.row);
    p.speed = Rect::new(p.full.x - s.xs - t.row * 1.5, bar, t.row * 1.5, t.row);
    // The tools in groups, right to left before the view's speed and full screen:
    // the picture's shape, snapping, what is put at the playhead, and the history.
    let mut x = p.speed.x;
    for group in [
        &[Tool::Scale][..],
        &[Tool::Snap],
        &[Tool::Title, Tool::Marker, Tool::Razor],
        &[Tool::Redo, Tool::Undo],
    ] {
        x -= s.lg - s.xs;
        for tool in group {
            x -= s.xs + t.row;
            p.tools.push((*tool, Rect::new(x, bar, t.row, t.row)));
        }
    }
    if app.clips.field == Some(Field::Shape)
        && let Some((_, tool)) = p.tools.iter().find(|(tool, _)| *tool == Tool::Scale)
    {
        let (w, h) = (t.row * 4.0, t.row + 2.0 * s.xs);
        p.shape_draft = Some(Rect::new(
            tool.x + (tool.w - w) / 2.0,
            p.handle.y - s.sm - h,
            w,
            h,
        ));
    }
    p.tools.reverse();
    let head_x = p.handle.x + pad;
    let left = head_x + t.lane_head + s.sm;
    let lanes_w = (inner_right - left).max(t.row);
    p.scrub = Rect::new(left, bar + t.row + bar_gap, lanes_w, lanes_h);
    p.ruler = Rect::new(left, p.scrub.y, lanes_w, ruler_h);
    p.film = Rect::new(left, p.scrub.y + ruler_h + titles_h, lanes_w, t.film);
    if let Some(e) = app.editor.as_ref() {
        titles_layout(&mut p, e, head_x, left, lanes_w, tokens);
        trims_layout(&mut p, e, tokens);
    }
    // The selected piece's speed, right-aligned in the film's head as the
    // tracks' controls are in theirs.
    if app.editor.as_ref().and_then(|e| e.selection()).is_some() {
        let b = t.lane;
        let cy = p.film.y + (p.film.h - b) / 2.0;
        let pitch_w = t.row * 2.0;
        let pitch = Rect::new(head_x + t.lane_head - pitch_w, cy, pitch_w, b);
        let faster = Rect::new(pitch.x - s.sm - b, cy, b, b);
        let speed_w = t.row * 1.5;
        let speed = Rect::new(faster.x - s.xs - speed_w, cy, speed_w, b);
        let slower = Rect::new(speed.x - s.xs - b, cy, b, b);
        p.piece = Some(PieceSpot {
            slower,
            speed,
            faster,
            pitch,
        });
    }
    if let Some(e) = app.editor.as_ref() {
        knobs_layout(&mut p, e, c, tokens);
    }
    let mut y = p.film.y + p.film.h;
    let b = t.lane;
    let mut first = true;
    for i in 0..tracks {
        if !shown(i) {
            p.lanes.push(Rect::default());
            p.tracks.push(TrackSpot::default());
            continue;
        }
        y += if first { split } else { s.xs };
        first = false;
        p.lanes.push(Rect::new(left, y, lanes_w, lane));
        // A roomy lane keeps its head's controls their size, in its middle.
        let row = Rect::new(head_x, y, t.lane_head, lane);
        let cy = y + (lane - b) / 2.0;
        let volume_w = t.row * 3.0;
        let volume = Rect::new(
            row.x + row.w - volume_w + t.handle,
            cy,
            volume_w - 2.0 * t.handle,
            b,
        );
        let solo = Rect::new(row.x + row.w - volume_w - s.sm - b, cy, b, b);
        let mute = Rect::new(solo.x - s.xs - b, cy, b, b);
        p.tracks.push(TrackSpot {
            row,
            mute,
            solo,
            volume,
        });
        y += lane;
    }

    // The stage over the handle: the picture at the shape of what is shown (the
    // clip's or its webcam file's), as large as fits under its head row, the two
    // together in the middle.
    let aspect = picture_shape(app, opened);
    let head_h = t.row + s.sm;
    let stage = Rect::new(x0, top, w, (p.handle.y - s.md - top).max(t.row));
    let fit_h = (stage.h - head_h).max(t.row);
    let (vw, vh) = fit_in((stage.w, fit_h), aspect);
    let head_y = stage.y + ((stage.h - head_h - vh) / 2.0).max(0.0);
    p.video = Rect::new(stage.x + (stage.w - vw) / 2.0, head_y + head_h, vw, vh);
    head_layout(
        &mut p,
        entry.map_or(0, |e| e.tags.len()),
        app.clips.field == Some(Field::Tag),
        head_y,
        (x0, right),
        tokens,
    );
    let rim = t.hairline * 2.0;
    p.picture = Rect::new(
        p.video.x + rim,
        p.video.y + rim,
        p.video.w - 2.0 * rim,
        p.video.h - 2.0 * rim,
    );
    p.rest_video = p.video;
    // The export page: open, the picture is on its stage.
    if let Some(e) = app.editor.as_ref() {
        let webcam = entry.is_some_and(|e| e.webcam);
        let page = page_layout(app, e, p.area, webcam, tokens);
        p.page_open = e.page;
        if e.page {
            p.video = page.video;
            p.picture = page.picture;
        }
        p.page = Some(page);
    }
    // The crop shows on the picture, to be moved, while the share panel or the
    // export page is open; otherwise the picture plays whole.
    p.crop = app
        .editor
        .as_ref()
        .filter(|e| e.panel || e.page)
        .and_then(|e| e.crop_on(p.picture));
    // The titles showing at the playhead, on the frame the export makes.
    if let Some(e) = app.editor.as_ref() {
        let frame = e.crop_on(p.picture).unwrap_or(p.picture);
        for (i, title, _) in e.shown_titles(e.at_us) {
            let Some(i) = i else {
                continue;
            };
            let key = crate::editor::title_key(&title.words);
            if let Some((_, drawn)) = app.text_pictures.get(&key) {
                let r = crate::editor::title_rect(&title, frame, (drawn.width, drawn.height));
                p.title_boxes.push((i, r));
            }
        }
    }

    // The share panel under the head row's share button.
    if let Some(e) = app.editor.as_ref() {
        let webcam = entry.is_some_and(|e| e.webcam);
        p.panel = Some(panel_layout(app, e, p.share, webcam, c, tokens));
        p.panel_open = e.panel;
    }
    p
}

/// The chosen place's caps, when it offers a choice of them.
pub(crate) fn offered_caps(app: &App) -> Vec<f64> {
    app.destination()
        .and_then(|i| app.presets.presets.get(i))
        .map(|p| p.caps.clone())
        .filter(|caps| caps.len() > 1)
        .unwrap_or_default()
}

/// Destination `numbers` as tiles from `y`, as many across as fit `inner` from `x`,
/// `gap` apart and each row centered, each with its name under it. How tall they are.
fn tile_rows(
    panel: &mut ExportPanel,
    numbers: std::ops::RangeInclusive<usize>,
    (x, y, inner): (f64, f64, f64),
    gap: f64,
    tokens: &Tokens,
) -> f64 {
    let (tile, s) = (tokens.layout.export_tile, &tokens.space);
    let across = (((inner + gap) / (tile + gap)).floor() as usize).max(1);
    let cell = tile + s.xs + tokens.type_.label * tokens.type_.line;
    let n = numbers.clone().count();
    for (i, number) in numbers.enumerate() {
        let (row, col) = (i / across, i % across);
        let in_row = (n - row * across).min(across) as f64;
        let row_w = in_row * tile + (in_row - 1.0) * gap;
        let at = (
            x + (inner - row_w) / 2.0 + col as f64 * (tile + gap),
            y + row as f64 * (cell + s.sm),
        );
        panel
            .tiles
            .push((number, Rect::new(at.0, at.1, tile, cell)));
    }
    let rows = n.div_ceil(across) as f64;
    (rows * cell + (rows - 1.0) * s.sm).max(0.0)
}

/// The settings that say how the picture is encoded: its size, its frame rate, and
/// its quality or the size it is held to.
pub(crate) const OUTS: usize = 3;

/// The export page over `area`, in place of the editor: back and the title across the
/// head; the picture as large as fits, play under it; and one panel at the right,
/// its head level with the picture's: the destinations as tiles, a file first, then
/// each setting on a row, its name at the row's head, only those that matter for what
/// is chosen; then what it makes, export and what was made.
fn page_layout(
    app: &App,
    e: &crate::editor::Editor,
    area: Rect,
    webcam: bool,
    tokens: &Tokens,
) -> PageLayout {
    let (t, s) = (&tokens.layout, &tokens.space);
    let mut g = PageLayout {
        back: Rect::new(area.x, area.y, t.row, t.row),
        ..PageLayout::default()
    };
    let px = area.x + area.w - t.export_settings;
    // The stage beside the panel: the picture with its foot row under it, the two in
    // the middle of the stage.
    let body = area.y + t.row + s.md;
    let sw = (px - s.lg - area.x).max(t.row);
    g.title = Rect::new(
        g.back.x + g.back.w + s.sm,
        area.y,
        (sw - g.back.w - s.sm).max(t.row),
        t.row,
    );
    let room = (area.y + area.h - body - t.row - s.md).max(t.row);
    let (fw, fh) = e.frame();
    let (vw, vh) = fit_in((sw, room), f64::from(fw.max(1)) / f64::from(fh.max(1)));
    let top = body + (room - vh) / 2.0;
    g.video = Rect::new(area.x + (sw - vw) / 2.0, top, vw, vh);
    let rim = t.hairline * 2.0;
    g.picture = Rect::new(
        g.video.x + rim,
        g.video.y + rim,
        g.video.w - 2.0 * rim,
        g.video.h - 2.0 * rim,
    );
    let foot = top + vh + s.md;
    g.play = Rect::new(g.video.x.min(area.x + sw - t.row), foot, t.row, t.row);
    let time = Rect::new(g.play.x + g.play.w + s.sm, foot, t.row * 4.0, t.row);
    if time.x + time.w <= area.x + sw {
        g.time = time;
    }

    // The panel. Its head stands where it would with every row and what was made
    // under it, so nothing above moves as rows come and go.
    let m = &mut g.panel;
    let (x_in, inner) = (px + t.inset, t.export_settings - 2.0 * t.inset);
    let presets = app.presets.presets.len();
    let tiles = tile_rows(m, 0..=presets, (x_in, 0.0, inner), s.lg, tokens);
    let line = tokens.type_.label * tokens.type_.line;
    let action = t.row + s.sm;
    let rows = (2 + usize::from(webcam) + OUTS) as f64;
    let fixed = 2.0 * t.inset + tiles + s.lg + rows * t.row + line + s.md + action + s.sm + t.row;
    // A short window closes the rows up a little rather than running past its foot.
    let air = ((area.h - fixed) / rows).clamp(s.xs, s.md);
    let pitch = t.row + air;
    let head = g
        .video
        .y
        .min(area.y + area.h - fixed - rows * air)
        .max(area.y);
    let mut y = head + t.inset;
    for (_, r) in &mut m.tiles {
        r.y += y;
    }
    y += tiles + s.lg;
    let slots = |n: usize, i: usize, y: f64| {
        let part = (inner - t.export_names) / n.max(1) as f64;
        let x = x_in + t.export_names + i as f64 * part;
        Rect::new(x, y, part, t.row)
    };
    let name = |y: f64| Rect::new(x_in, y, t.export_names, t.row);
    m.labels.push((strings::FORMAT, name(y)));
    let formats = app.formats();
    for (i, f) in formats.iter().enumerate() {
        m.formats.push((*f, slots(formats.len(), i, y)));
    }
    y += pitch;
    m.labels.push((strings::CROP, name(y)));
    let shapes: Vec<Option<Aspect>> = std::iter::once(None)
        .chain(Aspect::ALL.into_iter().map(Some))
        .collect();
    for (i, shape) in shapes.iter().enumerate() {
        m.shapes.push((*shape, slots(shapes.len(), i, y)));
    }
    y += pitch;
    if webcam {
        m.webcam = Some(Rect::new(x_in, y, inner, t.row));
        y += pitch;
    }
    // How the picture is encoded. A file in the clip's own format is copied as it is,
    // and a place with one cap has nothing to choose for its size.
    let sizes = app.out_sizes();
    let rates = app.out_rates();
    let caps = offered_caps(app);
    let at = |i: usize| y + i as f64 * pitch;
    for (i, v) in sizes.iter().enumerate() {
        m.sizes.push((*v, slots(sizes.len(), i, at(0))));
    }
    for (i, v) in rates.iter().enumerate() {
        m.rates.push((*v, slots(rates.len(), i, at(1))));
    }
    for (i, cap) in caps.iter().enumerate() {
        m.caps.push((*cap, slots(caps.len(), i, at(2))));
    }
    m.outs.push((strings::RESOLUTION, name(at(0))));
    m.outs.push((strings::FRAME_RATE, name(at(1))));
    m.outs_shown = app.outs_shown();
    if caps.is_empty() {
        m.outs.push((strings::QUALITY_LEVEL, name(at(2))));
        // Room at its right for the bitrate in numbers.
        let value = t.row * 2.5;
        m.quality = Some(Rect::new(
            x_in + t.export_names + t.handle,
            at(2),
            inner - t.export_names - value - 2.0 * t.handle,
            t.row,
        ));
    } else {
        m.outs.push((strings::SIZE, name(at(2))));
    }
    // The foot: what it makes, export, and what was made.
    y = at(m.outs_shown) - air + s.lg;
    m.makes = Rect::new(x_in, y, inner, line);
    y += line + s.md;
    m.export = Rect::new(x_in, y, inner, action);
    y += action;
    if e.made.is_some() {
        y += s.sm;
        let count = 2 + usize::from(app.webhook);
        let chip = (inner - (count - 1) as f64 * s.sm) / count as f64;
        let at = |i: usize| Rect::new(x_in + i as f64 * (chip + s.sm), y, chip, t.row);
        m.copy = Some(at(0));
        m.reveal = Some(at(1));
        m.send = app.webhook.then(|| at(2));
        y += t.row;
    }
    m.rect = Rect::new(px, head, t.export_settings, y + t.inset - head);
    g
}

/// The export panel, open under `button` at the right of `content`,
/// as far from the picture's middle as it can be, so the crop on the picture
/// stays in view. In the order the choices are made: the destinations
/// in rows of tiles, each with its name under it; its caps and what it makes, in
/// numbers; the picture's shapes as one segmented row; the webcam's row when the
/// clip has a webcam file; export across the foot; and once a render is made,
/// copy, reveal and send under it.
fn panel_layout(
    app: &App,
    e: &crate::editor::Editor,
    button: Rect,
    webcam: bool,
    content: Rect,
    tokens: &Tokens,
) -> ExportPanel {
    let (t, s) = (&tokens.layout, &tokens.space);
    let w = t.export_panel;
    let inner = w - 2.0 * t.inset;
    let x = (content.x + content.w - t.gutter - w).max(content.x + t.gutter);
    let x_in = x + t.inset;
    let top = button.y + button.h + s.sm;
    let mut y = top + t.inset;
    let mut panel = ExportPanel::default();
    // The presets.
    let n = app.presets.presets.len();
    y += tile_rows(&mut panel, 1..=n, (x_in, y, inner), s.sm, tokens) + s.lg;
    // The chosen place's caps, when it offers a choice.
    let caps = offered_caps(app);
    if !caps.is_empty() {
        let part = inner / caps.len() as f64;
        for (i, cap) in caps.into_iter().enumerate() {
            panel
                .caps
                .push((cap, Rect::new(x_in + i as f64 * part, y, part, t.row)));
        }
        y += t.row + s.sm;
    }
    // What the chosen place makes of the edits: with its caps, the
    // place's constraints, before the shape the hand picks.
    let line = tokens.type_.label * tokens.type_.line;
    panel.makes = Rect::new(x_in, y, inner, line);
    y += line + s.lg;
    // The shapes: the whole picture, then each crop shape, one segmented row.
    let shapes: Vec<Option<Aspect>> = std::iter::once(None)
        .chain(Aspect::ALL.into_iter().map(Some))
        .collect();
    let part = inner / shapes.len() as f64;
    for (i, shape) in shapes.into_iter().enumerate() {
        panel
            .shapes
            .push((shape, Rect::new(x_in + i as f64 * part, y, part, t.row)));
    }
    y += t.row;
    if webcam {
        y += s.md;
        panel.webcam = Some(Rect::new(x_in, y, inner, t.row));
        y += t.row;
    }
    y += s.lg;
    let action = t.row + s.sm;
    panel.export = Rect::new(x_in, y, inner, action);
    y += action;
    if e.made.is_some() {
        y += s.sm;
        let count = 2 + usize::from(app.webhook);
        let chip = (inner - (count - 1) as f64 * s.sm) / count as f64;
        let at = |i: usize| Rect::new(x_in + i as f64 * (chip + s.sm), y, chip, t.row);
        panel.copy = Some(at(0));
        panel.reveal = Some(at(1));
        if app.webhook {
            panel.send = Some(at(2));
        }
        y += t.row;
    }
    panel.rect = Rect::new(x, top, w, y + t.inset - top);
    panel
}

/// The head row on the picture, at `y`, lined up with the picture's
/// edges (or wider, centered on it, held in `bounds`, where the picture is too
/// narrow for it): close at the right and export before it; before
/// them delete, the star, a new tag (typed in a chip of its own while `typing`) and
/// as many of the `tags` as fit, right to left; the title takes the rest.
fn head_layout(
    p: &mut PlayerLayout,
    tags: usize,
    typing: bool,
    y: f64,
    bounds: (f64, f64),
    tokens: &Tokens,
) {
    let (t, s) = (&tokens.layout, &tokens.space);
    let buttons = 5.0 * t.row + t.export_button + 2.0 * s.xs + 2.0 * s.sm + s.lg;
    let least = t.lane_head + s.lg + s.sm + buttons;
    let room = (bounds.1 - bounds.0).max(0.0);
    let w = p.video.w.max(least).min(room);
    let x0 = (p.video.x + (p.video.w - w) / 2.0).clamp(bounds.0, (bounds.1 - w).max(bounds.0));
    let right = x0 + w;
    p.close = Rect::new(right - t.row, y, t.row, t.row);
    p.export_button = Rect::new(
        p.close.x - s.sm - t.export_button,
        y,
        t.export_button,
        t.row,
    );
    p.share = Rect::new(p.export_button.x - s.sm - t.row, y, t.row, t.row);
    p.trash = Rect::new(p.share.x - s.lg - t.row, y, t.row, t.row);
    p.star = Rect::new(p.trash.x - s.xs - t.row, y, t.row, t.row);
    p.add_tag = Rect::new(p.star.x - s.xs - t.row, y, t.row, t.row);
    let chip = t.row * 2.4;
    let stop = x0 + t.lane_head + s.lg;
    let mut end = p.add_tag.x - s.sm;
    // One typed has room for a few words, and never more than half the row's.
    if typing {
        let w = (2.0 * chip + s.xs).min((end - x0) / 2.0);
        p.tag_draft = Some(Rect::new(end - w, y, w, t.row));
        end -= w + s.xs;
    }
    // As many tags as fit, the newest ones, so one just kept is seen; one is,
    // however narrow the row, unless one is being typed there.
    let fit = ((end - stop + s.xs) / (chip + s.xs)).floor().max(0.0) as usize;
    let n = tags.min(fit.max(usize::from(!typing)));
    let mut x = end - n as f64 * (chip + s.xs) + s.xs;
    let first = x;
    for i in tags - n..tags {
        p.tags.push((i, Rect::new(x, y, chip, t.row)));
        x += chip + s.xs;
    }
    let title_w = (first - s.lg - x0).max(t.row);
    p.title = Rect::new(x0, y, title_w, t.row);
}

/// The titles' lane: over the filmstrip, each title's stretch on it, and
/// the selected one's size at its head, right-aligned as the pieces' speed is.
fn titles_layout(
    p: &mut PlayerLayout,
    e: &crate::editor::Editor,
    head_x: f64,
    left: f64,
    lanes_w: f64,
    tokens: &Tokens,
) {
    let (t, s) = (&tokens.layout, &tokens.space);
    p.titles_lane = Rect::new(left, p.ruler.y + p.ruler.h, lanes_w, t.lane);
    let lane = p.titles_lane;
    let inside = |x: f64| x.clamp(lane.x, lane.x + lane.w);
    for (i, title) in e.edits().titles.iter().enumerate() {
        let x0 = inside(e.x_of(title.from_us, p.film));
        let x1 = inside(e.x_of(title.to_us, p.film));
        if x1 - x0 >= 1.0 {
            p.title_bars
                .push((i, Rect::new(x0, lane.y, x1 - x0, lane.h)));
        }
    }
    if e.title_selection().is_some() || e.drafting.is_some() {
        let b = t.lane;
        let bigger = Rect::new(head_x + t.lane_head - b, lane.y, b, b);
        let smaller = Rect::new(bigger.x - s.xs - b, lane.y, b, b);
        p.title_size = Some((smaller, bigger));
    }
}

/// The selected piece's trim handles: within the hand's reach
/// (`layout.handle`) of each of its edges in view, on the film.
fn trims_layout(p: &mut PlayerLayout, e: &crate::editor::Editor, tokens: &Tokens) {
    let reach = tokens.layout.handle;
    let film = p.film;
    let Some(span) = e
        .selection()
        .and_then(|i| e.edits().spans().get(i).copied())
    else {
        return;
    };
    for (tail, t) in [(false, span.start), (true, span.end)] {
        let x = e.x_of(t, film);
        if x >= film.x - 0.5 && x <= film.x + film.w + 0.5 {
            p.trims
                .push((tail, Rect::new(x - reach, film.y, 2.0 * reach, film.h)));
        }
    }
}

/// The transitions' knobs: on the film's lower edge, on each cut
/// between pieces, and just inside each piece's edge beside black (where the
/// piece is wide enough for both of its own). Then the open one's menu, over the
/// film at its knob where it fits in `content`, else under the knob.
fn knobs_layout(p: &mut PlayerLayout, e: &crate::editor::Editor, content: Rect, tokens: &Tokens) {
    let (t, s) = (&tokens.layout, &tokens.space);
    let d = t.icon + 2.0 * s.xs;
    let film = p.film;
    let cy = film.y + film.h;
    let spans = e.edits().spans();
    for k in e.knobs() {
        let x = e.x_of(k.at_us, film);
        let cx = if k.between {
            x
        } else {
            let span = spans[k.knob.piece];
            let wide = e.x_of(span.end, film) - e.x_of(span.start, film);
            if wide < 2.0 * (d + s.xs) {
                continue;
            }
            if k.knob.out {
                x - d / 2.0 - s.xs
            } else {
                x + d / 2.0 + s.xs
            }
        };
        if cx - d / 2.0 < film.x - 0.5 || cx + d / 2.0 > film.x + film.w + 0.5 {
            continue;
        }
        p.knobs.push((k.knob, Rect::centered(cx, cy, d, d)));
    }
    let Some(open) = e.knob else {
        return;
    };
    let Some(anchor) = p.knobs.iter().find(|(k, _)| *k == open).map(|(_, r)| *r) else {
        return;
    };
    let blends: &[Blend] = if !open.out && e.edits().joined(open.piece) {
        &[Blend::Cut, Blend::Dissolve, Blend::Dip]
    } else {
        &[Blend::Cut, Blend::Dip]
    };
    let w = t.row * 5.0;
    let h = (blends.len() + 1) as f64 * t.row + 2.0 * s.xs;
    let x = (anchor.center().0 - w / 2.0)
        .min(content.x + content.w - s.sm - w)
        .max(content.x + s.sm);
    // Over the film, so the stretch it sets stays in view.
    let above = film.y - s.xs - h;
    let y = if above >= content.y + s.sm {
        above
    } else {
        anchor.y + anchor.h + s.xs
    };
    let rect = Rect::new(x, y, w, h);
    let row = |i: usize| {
        Rect::new(
            rect.x + s.xs,
            rect.y + s.xs + i as f64 * t.row,
            rect.w - 2.0 * s.xs,
            t.row,
        )
    };
    let lengths = row(blends.len());
    p.transition = Some(TransitionMenu {
        rect,
        blends: blends
            .iter()
            .enumerate()
            .map(|(i, b)| (*b, row(i)))
            .collect(),
        shorter: Rect::new(lengths.x, lengths.y, t.row, t.row),
        length: Rect::new(lengths.x + t.row, lengths.y, lengths.w - 2.0 * t.row, t.row),
        longer: Rect::new(lengths.x + lengths.w - t.row, lengths.y, t.row, t.row),
    });
}

/// When a clip was taken, as its card says it: "Today · 4:32 PM",
/// "Yesterday · 9:05 AM", "Dec 1 · 6:00 PM", with the year when it is not this one.
/// `local` is the clip's start, `YYYY-MM-DDTHH:MM:SS`; `today` and `yesterday` are
/// dates. Empty when the start is unknown.
pub fn when(local: &str, today: &str, yesterday: &str) -> String {
    let number =
        |range: std::ops::Range<usize>| local.get(range).and_then(|t| t.parse::<u32>().ok());
    let (Some(date), Some(year), Some(month), Some(day)) =
        (local.get(..10), number(0..4), number(5..7), number(8..10))
    else {
        return String::new();
    };
    let day_name = if date == today {
        strings::TODAY.to_owned()
    } else if date == yesterday {
        strings::YESTERDAY.to_owned()
    } else {
        let name = strings::MONTHS
            .get(month.saturating_sub(1) as usize)
            .copied()
            .unwrap_or_default();
        let this_year = today.get(..4).and_then(|y| y.parse::<u32>().ok());
        if this_year == Some(year) {
            format!("{name} {day}")
        } else {
            format!("{name} {day} {year}")
        }
    };
    match (number(11..13), number(14..16)) {
        (Some(hour), Some(minute)) => {
            let half = if hour < 12 { strings::AM } else { strings::PM };
            let twelve = match hour % 12 {
                0 => 12,
                h => h,
            };
            format!("{day_name} {} {twelve}:{minute:02} {half}", strings::DOT)
        }
        _ => day_name,
    }
}

/// A clip's length as minutes and seconds.
pub fn length_text(ms: u64) -> String {
    let s = (ms + 500) / 1000;
    format!("{}:{:02}", s / 60, s % 60)
}

/// Track `i`'s mix as its lane shows it: the edits' while the clip is open in the
/// editor, else the player's.
pub fn track_mix(app: &App, i: usize) -> glint_player::TrackMix {
    match &app.editor {
        Some(e) => {
            let edit = e.edits().track(i);
            glint_player::TrackMix {
                volume: edit.volume.min(1.0),
                muted: !edit.on,
                derived: false,
            }
        }
        None => app.playback.mix.tracks.get(i).copied().unwrap_or_default(),
    }
}

fn role_icon(role: TrackRole) -> Icon {
    match role {
        TrackRole::Game => Icon::Gamepad,
        TrackRole::Mic => Icon::Mic,
        TrackRole::App => Icon::App,
        TrackRole::Mix => Icon::Mixer,
    }
}

fn lerp_rect(a: Rect, b: Rect, t: f64) -> Rect {
    Rect::new(
        a.x + (b.x - a.x) * t,
        a.y + (b.y - a.y) * t,
        a.w + (b.w - a.w) * t,
        a.h + (b.h - a.h) * t,
    )
}

/// How far a card has glided from where it was (0 there, 1 at rest).
fn glided(tokens: &Tokens, from: Timestamp, now: Timestamp) -> f64 {
    let length = tokens
        .beats(tokens.motion.library.collapse_beats)
        .as_secs_f64();
    let t = (now.saturating_since(from).as_secs_f64() / length.max(1e-6)).clamp(0.0, 1.0);
    tokens.ease(EasingName::Standard).ease(t)
}

/// How long the motion of the Clips tab lasts: gliding and collapsing, and
/// landing (a new card, the player opening or closing).
pub fn durations(tokens: &Tokens) -> (Duration, Duration, Duration) {
    (
        tokens.beats(tokens.motion.library.collapse_beats),
        tokens.beats(tokens.tiers.common.max_beats * 2.0),
        tokens.beats(tokens.motion.library.undo_beats),
    )
}

/// The player's rect at `now`: growing from its card, or shrinking back.
pub fn player_rect(
    tokens: &Tokens,
    opened: &Opened,
    video: Rect,
    reduced: bool,
    now: Timestamp,
) -> (Rect, f64) {
    let ctp = &tokens.motion.card_to_player;
    if let Some(closing) = opened.closing {
        let (t, e) = leaving(tokens, closing, ctp.close_beats, now);
        let mut open = opened.clone();
        open.closing = None;
        // From where it was: one closed as it opened turns back.
        let (was, there) = player_rect(tokens, &open, video, reduced, closing);
        // Whole until it is nearly on its card, whose own picture it then becomes.
        let fades = ctp.close_fade;
        let gone = ((t - (1.0 - fades)) / fades.max(1e-6)).clamp(0.0, 1.0);
        return if reduced || opened.from.w <= 0.0 {
            (was, there * (1.0 - e))
        } else {
            (lerp_rect(was, opened.from, e), there * (1.0 - gone))
        };
    }
    if reduced {
        let fade = tokens.beats(tokens.motion.reduced.fade_beats).as_secs_f64();
        let t = (now.saturating_since(opened.at).as_secs_f64() / fade.max(1e-6)).clamp(0.0, 1.0);
        return (video, tokens.ease(EasingName::Standard).ease(t));
    }
    if opened.keyboard {
        let curve = tokens.ease(EasingName::Standard);
        let mut p = Tween::rest(0.0, curve);
        p.go(opened.at, 1.0, tokens.beats(ctp.keyboard_beats), curve);
        return (lerp_rect(opened.from, video, p.value(now)), 1.0);
    }
    let params = tokens.spring(ctp.spring);
    let spring = |a: f64, b: f64| {
        let mut s = Spring::new(params, Rest::PIXELS, a);
        s.retarget(opened.at, b);
        s.value(now)
    };
    let from = opened.from;
    (
        Rect::new(
            spring(from.x, video.x),
            spring(from.y, video.y),
            spring(from.w, video.w),
            spring(from.h, video.h),
        ),
        1.0,
    )
}

/// How far a clip closed at `closing` has left at `now`, of `beats`: its share of the
/// time, and of the way.
fn leaving(tokens: &Tokens, closing: Timestamp, beats: f64, now: Timestamp) -> (f64, f64) {
    let length = tokens.beats(beats).as_secs_f64();
    let t = (now.saturating_since(closing).as_secs_f64() / length.max(1e-6)).clamp(0.0, 1.0);
    (t, tokens.ease(EasingName::Standard).ease(t))
}

/// Draws the Clips tab.
pub(crate) fn draw(p: &mut Painter<'_>, app: &App, l: &ClipsLayout, now: Timestamp) {
    let tokens = p.tokens;
    let clips = &app.clips;
    // The library steps away while a clip is open: its cards would
    // otherwise sit under the transport and show through the panel.
    let back = clips.opened.as_ref().map_or(0.0, |o| {
        let at = |now| glided(tokens, o.at, now);
        let ctp = &tokens.motion.card_to_player;
        o.closing.map_or_else(
            || at(now),
            |c| at(c) * (1.0 - leaving(tokens, c, ctp.close_beats, now).1),
        )
    });
    let whole = p.alpha;
    p.alpha = whole * (1.0 - back);
    // The list under the toolbar: what scrolls up passes beneath its game's name,
    // fading.
    list(p, app, l, now);
    toolbar(p, app, l);
    p.alpha = whole;
    if let Some(a) = &l.arranger {
        arranger(p, app, a, now);
    }
    toast(p, app, l, now);
    if let (Some(opened), Some(layout)) = (&clips.opened, l.player.as_ref().or(l.leaving.as_ref()))
    {
        // It goes back to where its card is now, or fades where it is if that is not
        // in view.
        let mut opened = opened.clone();
        if opened.closing.is_some() {
            let on = |s: &&Spot| {
                let e = clips.index.entries.get(s.entry);
                e.is_some_and(|e| e.id == opened.id)
            };
            opened.from = l.spots.iter().find(on).map(|s| s.rect).unwrap_or_default();
        }
        player(p, app, &opened, layout, now);
    }
}

fn toolbar(p: &mut Painter<'_>, app: &App, l: &ClipsLayout) {
    let tokens = p.tokens;
    let clips = &app.clips;
    // The search: lit while the library is searched.
    let seeking = app.seeking();
    p.chip(l.search, seeking, app.hover == Target::Search);
    p.icon(
        "search icon",
        Icon::Search,
        l.search.center(),
        if seeking { Ink::Accent } else { Ink::Secondary },
        1.0,
    );
    for (kind, r) in &l.kinds {
        let on = clips.query.kind == *kind;
        p.chip(*r, on, app.hover == Target::Kind(*kind));
        let icon = match kind {
            Kind::Clip => Icon::Clips,
            Kind::Export => Icon::Export,
        };
        p.icon(
            "kind",
            icon,
            r.center(),
            if on { Ink::Accent } else { Ink::Secondary },
            1.0,
        );
    }
    let on = clips.query.favorites;
    p.chip(l.starred, on, app.hover == Target::Starred);
    p.icon(
        "starred",
        if on { Icon::Starred } else { Icon::Star },
        l.starred.center(),
        if on { Ink::Accent } else { Ink::Secondary },
        1.0,
    );
    if let Some(r) = l.review {
        p.chip(r, true, app.hover == Target::ReviewEnd);
        p.icon("review end", Icon::Close, r.center(), Ink::Accent, 1.0);
    }
    // The arrangement: lit while its popover is open.
    let open = app.arranger.open;
    p.chip(l.arrange, open, app.hover == Target::Sort);
    p.icon(
        "arrange",
        Icon::Arrange,
        l.arrange.center(),
        if open { Ink::Accent } else { Ink::Secondary },
        1.0,
    );
    // The keyboard's place among the chips.
    let focused = l
        .kinds
        .iter()
        .map(|(kind, r)| (Target::Kind(*kind), *r))
        .chain([
            (Target::Search, l.search),
            (Target::Starred, l.starred),
            (Target::Sort, l.arrange),
        ])
        .chain(l.review.map(|r| (Target::ReviewEnd, r)))
        .find(|(t, _)| app.focus == Some(*t));
    if let Some((_, r)) = focused {
        p.focus_ring(r, tokens.shape.radius_sm);
    }
}

/// The arrangement popover: the Island's glass and rim, fading in over
/// `arrange_beats` as it grows from `arrange_from` of its size about the sort
/// control's corner, and out the same way. Each line its name; the chosen ones
/// marked with the accent's check and ink; the keyboard's line and the hand's lit.
fn arranger(p: &mut Painter<'_>, app: &App, l: &ArrangeLayout, now: Timestamp) {
    use crate::arrange::{Choice, choices, chosen};
    let shown = app.arranger.shown(now);
    if shown <= 0.0 {
        return;
    }
    let tokens = p.tokens;
    let (t, s) = (&tokens.layout, &tokens.space);
    let whole = p.alpha;
    p.alpha = whole * shown;
    let mark = p.mark();
    let radius = tokens.shape.radius_lg;
    p.shadow("arrange shadow", l.rect, radius);
    p.glass_item("arrange", l.rect, radius, Surface::Chrome);
    for r in &l.rules {
        p.fill("arrange rule", *r, 0.0, Ink::Line, 1.0);
    }
    let prefs = &app.clips.prefs;
    for (i, (choice, r)) in choices(prefs).into_iter().zip(&l.rows).enumerate() {
        let on = chosen(prefs, choice);
        // One line lit, the last the hand or the keys came to.
        let light = app.line_light(Target::Sorted(i), now);
        if light > 0.0 {
            p.fill(
                "arrange line",
                *r,
                tokens.shape.radius_sm,
                Ink::Fill,
                tokens.look.hover * light,
            );
        }
        let name = match choice {
            Choice::ByGame => strings::GROUP_BY_GAME,
            Choice::Games(order) => {
                let at = crate::arrange::GAME_ORDERS.iter().position(|o| *o == order);
                at.and_then(|i| strings::GAME_ORDERS.get(i))
                    .copied()
                    .unwrap_or_default()
            }
            Choice::Clips(order) => {
                let at = crate::arrange::CLIP_ORDERS.iter().position(|o| *o == order);
                at.and_then(|i| strings::CLIP_ORDERS.get(i))
                    .copied()
                    .unwrap_or_default()
            }
        };
        let cy = r.y + r.h / 2.0;
        let ink = if on { Ink::Primary } else { Ink::Secondary };
        let room = (r.w - s.sm - t.row).max(0.0);
        p.text_within(
            "arrange name",
            name,
            tokens.type_.body,
            Weight::Regular,
            r.x + s.sm,
            cy,
            room,
            ink,
            1.0,
        );
        if on {
            // The window's own glyph size, as every menu's check.
            p.icon(
                "arrange check",
                Icon::Check,
                (r.x + r.w - t.row / 2.0, cy),
                Ink::Accent,
                1.0,
            );
        }
    }
    p.alpha = whole;
    let scale = app.arranger.scale(now, tokens, app.reduced);
    if scale < 1.0 {
        p.scale_since(mark, (l.rect.x + l.rect.w, l.rect.y), scale);
    }
}

/// The glyph of what `query` asks for beside the library's own clips: what is
/// typed, else the stars, else the exports. `None` when it asks for nothing more.
fn asked_for(query: &glint_core::library::Query) -> Option<Icon> {
    if !query.text.trim().is_empty() {
        Some(Icon::Search)
    } else if query.favorites {
        Some(Icon::Star)
    } else {
        (query.kind == Kind::Export).then_some(Icon::Export)
    }
}

/// A drop of glass about `center` holding `icon`, the one thing in an empty room.
/// Where it is.
fn empty_drop(p: &mut Painter<'_>, center: (f64, f64), icon: Icon, ink: Ink) -> Rect {
    let t = &p.tokens.layout;
    let drop = 2.0 * t.row;
    let size = t.icon * 1.5;
    let disc = Rect::centered(center.0, center.1, drop, drop);
    p.glass_item("empty drop", disc, drop / 2.0, Surface::Card);
    p.icon_sized("empty glyph", icon, center, size, ink, 1.0);
    disc
}

fn list(p: &mut Painter<'_>, app: &App, l: &ClipsLayout, now: Timestamp) {
    let tokens = p.tokens;
    let clips = &app.clips;
    // No clips yet: the keys that save one, under its glyph. The hotkey is the
    // person's own setting, so no text is added to say how. The glyph sits on a drop
    // of glass, the one thing in the empty room, and each key of the combination is
    // a keycap of its own, as on the keyboard. On the open sky, so in
    // primary ink (sky.rs: only primary keeps its contrast over the sky's lights).
    let known = clips.fresh || !clips.index.entries.is_empty();
    let nothing = known && clips.order().is_empty();
    let asked = nothing.then(|| asked_for(&clips.query)).flatten();
    if let Some(icon) = asked {
        // Nothing of what was asked for: the drop holds its glyph, quietly.
        empty_drop(p, l.list.center(), icon, Ink::Secondary);
    }
    if nothing && asked.is_none() && !app.hotkey.is_empty() {
        let (t, s, sh) = (&tokens.layout, &tokens.space, &tokens.shape);
        let (cx, cy) = l.list.center();
        let drop = 2.0 * t.row;
        let keys: Vec<&str> = app
            .hotkey
            .split('+')
            .map(str::trim)
            .filter(|k| !k.is_empty())
            .collect();
        let widths: Vec<f64> = keys
            .iter()
            .map(|k| (p.text_width(k, tokens.type_.body, Weight::Medium) + 2.0 * s.md).max(t.row))
            .collect();
        let total = widths.iter().sum::<f64>() + s.sm * keys.len().saturating_sub(1) as f64;
        let top = cy - (drop + s.lg + t.row) / 2.0;
        let disc = empty_drop(p, (cx, top + drop / 2.0), Icon::Press, Ink::Primary);
        let mut x = cx - total / 2.0;
        let y = disc.y + drop + s.lg;
        for (key, w) in keys.iter().zip(&widths) {
            let cap = Rect::new(x, y, *w, t.row);
            p.ground("empty key", cap, sh.radius_sm, false);
            p.outline(
                "empty key edge",
                cap,
                sh.radius_sm,
                Ink::Line,
                1.0,
                t.hairline,
            );
            p.centered("empty hotkey", key, cap, Ink::Primary);
            x += w + s.sm;
        }
        return;
    }
    // Each game's clips in a run of their own, fading under its name.
    let band = |group: usize| l.bands.get(group).copied().unwrap_or(l.edge);
    // The lit card lights the room round it, under every card.
    for spot in &l.spots {
        let Some(entry) = clips.index.entries.get(spot.entry) else {
            continue;
        };
        let light = glowing(app, entry, now);
        if light <= 0.0 {
            continue;
        }
        let Some(lit) = entry
            .thumbnail
            .as_ref()
            .and_then(|path| clips.thumbs.get(path))
            .and_then(Option::as_ref)
            .and_then(|picture| {
                let seen = crate::glow::whole(picture);
                let frame = (picture.width, picture.height);
                crate::glow::lit(&crate::glow::corners(&[seen], frame, tokens))
            })
        else {
            continue;
        };
        let mark = p.mark();
        let rect = grown(
            placed(app, tokens, entry, spot.rect, now),
            lifted(app, tokens, entry, now),
        );
        // A hint of its picture, not a glow.
        let lit = (lit.0, lit.1 * tokens.glass.bloom.card * light);
        p.bloom(
            false,
            "card light",
            (rect, tokens.shape.radius_md),
            lit,
            None,
        );
        p.fade_toward(mark, band(spot.group));
    }
    let mut run: Option<(usize, usize)> = None;
    for spot in &l.spots {
        if run.is_none_or(|(group, _)| group != spot.group) {
            if let Some((group, mark)) = run {
                p.fade_toward(mark, band(group));
            }
            run = Some((spot.group, p.mark()));
        }
        let Some(entry) = clips.index.entries.get(spot.entry) else {
            continue;
        };
        let rect = placed(app, tokens, entry, spot.rect, now);
        let (scale, alpha, glint) = match clips.arrivals.get(&entry.id) {
            Some(at) => {
                // A new clip lands at the top of its day with the glint pass.
                let mut spring = Spring::new(
                    tokens.spring(tokens.motion.library.arrival_spring),
                    Rest::UNIT,
                    tokens.motion.library.arrival_from,
                );
                spring.retarget(*at, 1.0);
                let mut glint = Glint::default();
                glint.trigger(*at, GlintKind::Full, app.reduced);
                let fade = glided(tokens, *at, now);
                let scale = if app.reduced { 1.0 } else { spring.value(now) };
                (scale, fade, glint.sample(tokens, now))
            }
            None => (1.0, 1.0, None),
        };
        // Toward the hand.
        let scale = scale * lifted(app, tokens, entry, now);
        // Chosen with the arrows, or come to with Tab: either outlines the
        // card, but only the chosen one is what F2 renames, so only its caption
        // shows a title being typed.
        let chosen = clips.selected.as_deref() == Some(entry.id.as_str());
        let picked = clips.picked.contains(&entry.id);
        let selected = chosen || picked || app.focus == Some(Target::Card(spot.entry));
        let hover = app.hover == Target::Card(spot.entry);
        // Its edge and its glass brighten with its light.
        let lit = glowing(app, entry, now);
        // The hand running along the card picks the moment shown.
        let moment = hover
            .then(|| {
                let (k, at) = crate::scrub::along(app.pointer.0, rect.x, rect.w, entry.duration_ms);
                app.scrub
                    .moment(&entry.id, at)
                    .map(|(at_us, picture)| Moment {
                        k,
                        at_us: *at_us,
                        picture,
                    })
            })
            .flatten();
        // How far its choosing has come: the state's, until it moves.
        let chose = app
            .marked
            .at(&entry.id, now)
            .unwrap_or(f64::from(u8::from(selected)))
            .clamp(0.0, 1.0);
        card(
            p,
            app,
            entry,
            rect,
            scale,
            alpha,
            glint,
            (selected, chose),
            lit,
            moment,
            now,
        );
        caption(p, app, entry, spot, rect, alpha, chosen);
    }
    if let Some((group, mark)) = run {
        p.fade_toward(mark, band(group));
    }
    // Deleted cards collapse where they were, under the
    // toolbar's edge.
    let mark = p.mark();
    for c in &clips.collapses {
        let t = glided(tokens, c.at, now);
        let to = tokens.motion.library.collapse_to;
        let scale = if app.reduced {
            1.0
        } else {
            1.0 - (1.0 - to) * t
        };
        card(
            p,
            app,
            &c.entry,
            c.rect,
            scale,
            1.0 - t,
            None,
            (false, 0.0),
            0.0,
            None,
            now,
        );
    }
    p.fade_toward(mark, l.edge);
    // The lens of the card under the hand comes and goes with its lift:
    // the cards the hand left keep theirs, fading, as they settle (they take no
    // presses: the layout has none of theirs).
    let shown = l.lens.as_ref().map(|lens| lens.entry);
    if !app.reduced {
        for spot in l.spots.iter().filter(|s| Some(s.entry) != shown) {
            let Some(entry) = clips.index.entries.get(spot.entry) else {
                continue;
            };
            let k = lens_in(app, entry, now);
            // A lift settles exactly at 0, so this is the lens gone.
            if k <= 0.0 {
                continue;
            }
            let lens = card_lens_layout(
                spot,
                entry.kind == Kind::Export,
                app.clips.reviewing(),
                tokens,
            );
            let mark = p.mark();
            lens_at(p, app, entry, &lens, k, now);
            p.fade_toward(mark, band(spot.group));
        }
    }
    // The lens shown, over every card, fading with its card: as far as its card is
    // lifted or chosen (whole at once when the keys chose it), whole with reduced
    // motion.
    if let Some(lens) = &l.lens
        && let Some(entry) = clips.index.entries.get(lens.entry)
    {
        let spot = l.spots.iter().find(|s| s.entry == lens.entry);
        let group = spot.map_or(0, |s| s.group);
        // It rides its card where the card glides.
        let lens = &spot.map_or(*lens, |s| {
            let at = placed(app, tokens, entry, s.rect, now);
            lens.moved(at.x - s.rect.x, at.y - s.rect.y)
        });
        let k = lens_in(app, entry, now);
        let mark = p.mark();
        lens_at(p, app, entry, lens, k, now);
        p.fade_toward(mark, band(group));
    }
    // The games' names over their clips, never faded: one kept under the toolbar
    // fades only as the next pushes it out.
    for (heading, r, shows) in &l.headings {
        let Heading::Game(name) = heading;
        // It glides with its cards when the list changes under it.
        let r = heading_at(app, tokens, name, *r, now);
        // Its icon at its left, then its name on the open sky in
        // primary ink, a little heavier than the light it was.
        let side = tokens.layout.game_icon;
        let mark = Rect::new(r.x, r.y + (r.h - side) / 2.0, side, side);
        emblem(p, app, name, mark, *shows);
        let x = mark.x + side + tokens.space.sm;
        p.text_within(
            "game",
            name,
            tokens.type_.heading,
            Weight::Regular,
            x,
            r.y + r.h / 2.0,
            (r.x + r.w - x).max(0.0),
            Ink::Primary,
            *shows,
        );
    }
}

/// How far in `entry`'s card has its lens, 0 to 1: as the hand comes to the card, or
/// the keys choose it; one they left lets go of it the same way. With reduced motion it
/// is there or not.
fn lens_in(app: &App, entry: &Entry, now: Timestamp) -> f64 {
    let clips = &app.clips;
    let chosen = clips.selected.as_ref().filter(|_| clips.keyed);
    let carries = clips.lensed.as_ref().or(chosen) == Some(&entry.id);
    if app.reduced {
        return f64::from(u8::from(carries));
    }
    let hand = app.hand_lens.at(&entry.id, now).unwrap_or(0.0);
    let keys = f64::from(u8::from(carries && chosen == Some(&entry.id)));
    let chose = app.chosen_lens.at(&entry.id, now).unwrap_or(keys);
    hand.max(chose).clamp(0.0, 1.0)
}

/// A game's icon in `r`: its own picture when one is known, else, quietly,
/// its name's first letter on a faint tile.
pub(crate) fn emblem(p: &mut Painter<'_>, app: &App, name: &str, r: Rect, alpha: f64) {
    let tokens = p.tokens;
    let radius = tokens.shape.radius_xs;
    if let Some(picture) = game_icon(app, name) {
        let picture = picture.clone();
        p.picture(false, "game icon", r, 0.0, radius, &picture, alpha);
        return;
    }
    p.fill("game mark", r, radius, Ink::Fill, tokens.look.hover * alpha);
    // The first letter, upper case, on the stack: nothing is made each frame.
    let mut letter = [0u8; 4];
    let initial = name
        .chars()
        .find(|c| c.is_alphanumeric())
        .and_then(|c| c.to_uppercase().next())
        .map_or("", |c| c.encode_utf8(&mut letter));
    let whole = p.alpha;
    p.alpha = whole * alpha;
    p.centered_sized(
        "game initial",
        initial,
        r,
        tokens.type_.body,
        Ink::Secondary,
    );
    p.alpha = whole;
}

/// How lit a card is at `now`, 0 to 1.
fn glowing(app: &App, entry: &Entry, now: Timestamp) -> f64 {
    app.lit.at(&entry.id, now).unwrap_or(0.0).clamp(0.0, 1.0)
}

/// How much bigger a card is at `now` as it lifts toward the hand.
fn lifted(app: &App, tokens: &Tokens, entry: &Entry, now: Timestamp) -> f64 {
    1.0 + tokens.motion.library.lift * app.lift.at(&entry.id, now).unwrap_or(0.0)
}

/// `r` grown `k` times about its middle.
fn grown(r: Rect, k: f64) -> Rect {
    let (cx, cy) = r.center();
    Rect::centered(cx, cy, r.w * k, r.h * k)
}

/// Where a game's name resting at `at` is drawn at `now`: there, or on its way.
pub(crate) fn heading_at(app: &App, tokens: &Tokens, name: &str, at: Rect, now: Timestamp) -> Rect {
    match app.clips.heading_glides.get(name) {
        Some(g) if !app.reduced => lerp_rect(g.from, at, glided(tokens, g.at, now)),
        _ => at,
    }
}

/// Where a card is at `now`: its place in the list, or on its way there.
pub(crate) fn placed(app: &App, tokens: &Tokens, entry: &Entry, at: Rect, now: Timestamp) -> Rect {
    match app.clips.glides.get(&entry.id) {
        Some(g) if !app.reduced => lerp_rect(g.from, at, glided(tokens, g.at, now)),
        _ => at,
    }
}

/// The moment of a clip a hand running along its card shows.
#[derive(Clone, Copy)]
struct Moment<'a> {
    /// Where across the card the hand is, 0 to 1.
    k: f64,
    /// The moment's time in the clip, µs.
    at_us: u64,
    /// Its picture.
    picture: &'a glint_ui::scene::Picture,
}

/// A card: the clip's picture behind a thin lit rim that
/// carries the glint pass, with its length at the foot's right and, when starred,
/// the star at the head's left, each on a small scrim so it reads on any frame.
/// Selected, it takes the accent edge; under the pointer, a lit one. With the hand
/// running along it, the moment under the hand instead of the picture,
/// its time instead of the length, and an accent line along the foot as far as the
/// hand.
#[expect(clippy::too_many_arguments, reason = "one card's look and place")]
fn card(
    p: &mut Painter<'_>,
    app: &App,
    entry: &Entry,
    rect: Rect,
    scale: f64,
    alpha: f64,
    glint: Option<glint_ui::motion::GlintSample>,
    (selected, chose): (bool, f64),
    lit: f64,
    moment: Option<Moment<'_>>,
    now: Timestamp,
) {
    let tokens = p.tokens;
    let t = &tokens.layout;
    let s = &tokens.space;
    let rect = Rect::centered(
        rect.center().0,
        rect.center().1,
        rect.w * scale,
        rect.h * scale,
    );
    let radius = tokens.shape.radius_md;
    let whole = p.alpha;
    p.alpha = whole * alpha;
    p.shadow("card shadow", rect, radius);
    p.glass_glint(
        "card",
        rect,
        radius,
        Surface::Card,
        glint,
        1.0 + (tokens.motion.library.lift_light - 1.0) * lit,
    );
    let rim = t.hairline;
    let inner = Rect::new(
        rect.x + rim,
        rect.y + rim,
        rect.w - 2.0 * rim,
        rect.h - 2.0 * rim,
    );
    let inner_radius = (radius - rim).max(0.0);
    let thumbnail = entry
        .thumbnail
        .as_ref()
        .and_then(|path| app.clips.thumbs.get(path))
        .and_then(|p| p.as_ref());
    if let Some(picture) = moment.map(|m| m.picture).or(thumbnail) {
        let picture = picture.clone();
        // Never stretched: a picture of another shape (an ultrawide or
        // a 4:3 game) shows its middle, cut to the card's shape.
        let whole = p.uv;
        let size = (picture.width, picture.height);
        p.uv = cover_uv((rect.w, rect.h), size);
        // An export is what was made of a clip, so its shape is shown: an upright or
        // a square one stands whole on the card, faint behind itself.
        let shape = f64::from(size.0.max(1)) / f64::from(size.1.max(1));
        let (w, h) = fit_in((inner.w, inner.h), shape);
        let whole_shape = entry.kind == Kind::Export && w < inner.w * SAME;
        let strength = if whole_shape {
            p.fill("thumb ground", inner, inner_radius, Ink::Well, 1.0);
            tokens.look.hidden
        } else {
            1.0
        };
        p.picture(false, "thumb", inner, 0.0, inner_radius, &picture, strength);
        p.uv = whole;
        if whole_shape {
            let (x, y) = inner.center();
            let at = Rect::centered(x, y, w, h);
            p.picture(false, "thumb whole", at, 0.0, 0.0, &picture, 1.0);
        }
    } else {
        // A picture still being read: the quiet well alone, for a moment. None to
        // show, ever: Glint's mark on it, quiet, so a card is never a hole and
        // never taken for one still coming. The well is the grounds',
        // sunk into the card's glass, never a lighter slab.
        p.fill("thumb placeholder", inner, inner_radius, Ink::Well, 1.0);
        if app.clips.pictureless(entry) {
            p.glint_mark("thumb glyph", inner.center(), t.mark, Ink::Secondary, 1.0);
        }
    }
    // Facts on the picture sit on a scrim, as a video's length does anywhere.
    let h = t.row * 0.7;
    let pad = s.sm;
    if let Some(m) = moment {
        // Along the foot's straight run, as far as the hand.
        let h = t.focus;
        let run = (inner.w - 2.0 * inner_radius).max(0.0);
        p.fill(
            "moment line",
            Rect::new(inner.x + inner_radius, inner.y + inner.h - h, run * m.k, h),
            h / 2.0,
            Ink::Accent,
            1.0,
        );
    }
    if entry.duration_ms > 0 {
        let text = length_text(moment.map_or(entry.duration_ms, |m| m.at_us / 1000));
        let width = p.text_width(&text, tokens.type_.label, Weight::SemiBold);
        let r = Rect::new(
            inner.x + inner.w - pad - width - 2.0 * s.sm,
            inner.y + inner.h - pad - h,
            width + 2.0 * s.sm,
            h,
        );
        // A pill, as a length reads on any player.
        p.fill(
            "card length",
            r,
            h / 2.0,
            Ink::Background,
            tokens.look.scrim,
        );
        p.text(
            "length",
            &text,
            tokens.type_.label,
            Weight::SemiBold,
            r.x + s.sm,
            r.y + r.h / 2.0,
            Ink::Primary,
            1.0,
        );
    }
    // The star gives way to the lens's own as that comes: one star at a time. An
    // export's lens has none.
    let star = if entry.favorite && entry.kind == Kind::Export {
        1.0
    } else if entry.favorite {
        1.0 - lens_in(app, entry, now)
    } else {
        0.0
    };
    if star > 0.0 {
        // Round, as the lens's beads and the length's pill are.
        let r = Rect::new(inner.x + pad, inner.y + pad, h, h);
        p.fill(
            "card star",
            r,
            h / 2.0,
            Ink::Background,
            tokens.look.scrim * star,
        );
        p.icon("starred", Icon::Starred, r.center(), Ink::Accent, star);
    }
    // Picked with others, it is checked too: an edge alone could be one card's.
    let picked = app.clips.picked.contains(&entry.id);
    if picked {
        let r = Rect::new(inner.x + pad, inner.y + inner.h - pad - h, h, h);
        p.fill("card picked", r, h / 2.0, Ink::Accent, chose);
        let icon = tokens.layout.fact_icon;
        p.icon_sized(
            "picked",
            Icon::Check,
            r.center(),
            icon,
            Ink::OnAccent,
            chose,
        );
    }
    // Selected, its edge is the accent, coming and going with its choosing;
    // come to with Tab, the keyboard's ring stands off it too, and
    // glides.
    let on_cards = matches!(app.focus, Some(Target::Card(_)));
    let focused = selected
        && match app.focus {
            Some(Target::Card(i)) => app
                .clips
                .index
                .entries
                .get(i)
                .is_some_and(|e| e.id == entry.id),
            _ => false,
        };
    if focused {
        p.outline("selected", rect, radius, Ink::Accent, 1.0, t.focus);
        p.focus_ring(rect, radius);
    } else if chose > 0.0 && (picked || !on_cards) {
        p.outline("selected", rect, radius, Ink::Accent, chose, t.focus);
    }
    // The accent edge takes the lit one's place as it comes.
    let lit = if focused { 0.0 } else { lit * (1.0 - chose) };
    if lit > 0.0 {
        p.outline(
            "card lit",
            rect,
            radius,
            Ink::Glacier,
            tokens.look.lit_edge * lit,
            t.hairline,
        );
        luminous(p, rect, radius, lit);
    }
    p.alpha = whole;
}

/// A card's luminous edge's outer light: the lavender just
/// outside its edge, `k` of it, so the hand's card is lit without a glow at rest or
/// a step in its neighbours.
fn luminous(p: &mut Painter<'_>, rect: Rect, radius: f64, k: f64) {
    let tokens = p.tokens;
    let w = tokens.layout.focus;
    let out = Rect::new(rect.x - w, rect.y - w, rect.w + 2.0 * w, rect.h + 2.0 * w);
    p.outline(
        "card halo",
        out,
        radius + w,
        Ink::Halo,
        tokens.look.lit_halo * k,
        w,
    );
}

/// How near a card's own shape a picture is taken for it, a share of its width: a
/// frame's odd pixel is no other shape.
const SAME: f64 = 0.98;

/// A file's size as it reads: `9.8 MB`, `124 MB`, `1.2 GB`.
pub(crate) fn size_text(bytes: u64) -> String {
    let mb = bytes as f64 / glint_core::presets::MB;
    if mb >= 1000.0 {
        format!("{:.1} {}", mb / 1000.0, strings::GIGABYTES)
    } else if mb >= 10.0 {
        format!("{mb:.0} {}", strings::MEGABYTES)
    } else {
        format!("{mb:.1} {}", strings::MEGABYTES)
    }
}

/// A card's caption under its picture: its title, else when it was
/// taken; the title being typed on the card selected; the tracks it holds at the
/// right, faint, or for an export how big it is, picture and file: what decides where
/// it can go.
fn caption(
    p: &mut Painter<'_>,
    app: &App,
    entry: &Entry,
    spot: &Spot,
    picture: Rect,
    alpha: f64,
    selected: bool,
) {
    let tokens = p.tokens;
    let (t, s, ty) = (&tokens.layout, &tokens.space, &tokens.type_);
    let whole = p.alpha;
    p.alpha = whole * alpha;
    // It follows the picture while the card glides.
    let r = Rect::new(
        picture.x,
        picture.y + picture.h + s.sm,
        picture.w,
        spot.caption.h,
    );
    let cy = r.y + r.h / 2.0;
    let export = entry.kind == Kind::Export;
    let glyphs: Vec<Icon> = entry
        .tracks
        .iter()
        .filter(|t| !t.derived && !export)
        .map(|t| role_icon(t.role))
        .chain((entry.webcam && !export).then_some(Icon::Camera))
        .collect();
    // Each a fact's glyph, read at a glance at any size of window.
    let glyph = t.fact_icon;
    let mut glyphs_w = glyphs.len() as f64 * (glyph + s.xs);
    for (k, icon) in glyphs.into_iter().rev().enumerate() {
        let x = r.x + r.w - glyph / 2.0 - k as f64 * (glyph + s.xs);
        p.icon_sized("track", icon, (x, cy), glyph, Ink::Secondary, 1.0);
    }
    if export {
        let lines = entry.width.min(entry.height);
        let mut facts = Vec::new();
        if lines > 0 {
            facts.push(format!("{lines}{}", strings::LINES));
        }
        if entry.bytes > 0 {
            facts.push(size_text(entry.bytes));
        }
        let facts = facts.join(&format!(" {} ", strings::DOT));
        glyphs_w = p.text_width(&facts, ty.label, Weight::Mono);
        let x = r.x + r.w - glyphs_w;
        p.text(
            "export facts",
            &facts,
            ty.label,
            Weight::Mono,
            x,
            cy,
            Ink::Secondary,
            1.0,
        );
    }
    let typing = selected
        && app.clips.showing().is_none()
        && matches!(app.clips.field, Some(Field::Title | Field::Tag));
    let (text, weight, ink) = if typing {
        (app.clips.draft.as_str(), Weight::SemiBold, Ink::Primary)
    } else if entry.has_title() {
        (entry.title.as_str(), Weight::SemiBold, Ink::Primary)
    } else {
        (spot.when.as_str(), Weight::Medium, Ink::Secondary)
    };
    let room = (r.w - glyphs_w - s.sm).max(0.0);
    if typing {
        p.chosen(
            "caption live",
            Rect::new(r.x - s.xs, r.y, room + s.xs, r.h),
            tokens.shape.radius_xs,
            1.0,
        );
    }
    let x = r.x + if typing { s.xs } else { 0.0 };
    let fresh = typing && app.clips.draft_fresh;
    if fresh {
        let w = p.text_width(text, ty.body, weight).min(room - 2.0 * s.xs);
        p.chosen_text("caption chosen", x, cy, w, ty.body);
    }
    if !typing || fresh {
        let room = room - if fresh { 2.0 * s.xs } else { 0.0 };
        p.text_within("caption", text, ty.body, weight, x, cy, room, ink, 1.0);
    } else {
        // Typed in, its end shows, by the caret.
        let room = room - 2.0 * s.xs;
        let w = p.text_tail("caption", text, ty.body, weight, x, cy, room, ink);
        p.fill(
            "caret",
            Rect::new(
                x + w + t.hairline,
                cy - ty.body * 0.6,
                t.hairline,
                ty.body * 1.2,
            ),
            0.0,
            Ink::Accent,
            1.0,
        );
    }
    p.alpha = whole;
}

/// A card's lens `k` of the way in: faded by it, and grown from
/// `motion.library.lens_from` of its size out of its top right corner, so its
/// beads come out of the card's corner as the card lifts.
fn lens_at(p: &mut Painter<'_>, app: &App, entry: &Entry, lens: &CardLens, k: f64, now: Timestamp) {
    let from = p.tokens.motion.library.lens_from;
    let whole = p.alpha;
    p.alpha = whole * k;
    let mark = p.mark();
    card_lens(p, app, entry, lens, now);
    p.alpha = whole;
    if k < 1.0 {
        let corner = (lens.rect.x + lens.rect.w, lens.rect.y);
        p.scale_since(mark, corner, from + (1.0 - from) * k);
    }
}

/// The selected card's lens: star, rename, share and delete,
/// each its own bead of the glass Studio's lens is made of, carrying the
/// selection's glint pass. The star is lit while the clip is starred; rename while
/// its title is typed; delete's glass turns red under the hand.
fn card_lens(p: &mut Painter<'_>, app: &App, entry: &Entry, lens: &CardLens, now: Timestamp) {
    let tokens = p.tokens;
    let t = &tokens.layout;
    let glint = app.glint.sample(tokens, now);
    let renaming = app.clips.field == Some(Field::Title);
    for (r, target) in lens.buttons() {
        let (icon, on) = match target {
            Target::CardStar(_) if entry.favorite => (Icon::Starred, true),
            Target::CardStar(_) => (Icon::Star, false),
            Target::CardKeep(_) => (Icon::Check, false),
            Target::CardRename(_) => (Icon::Text, renaming),
            Target::CardShare(_) => (Icon::Send, false),
            Target::CardCopy(_) => (Icon::Copy, false),
            Target::CardReveal(_) => (Icon::Folder, false),
            _ => (Icon::Trash, false),
        };
        let round = r.w.min(r.h) / 2.0;
        p.glass_glint("card bead", r, round, Surface::Popover, glint, 1.0);
        let hover = app.hover == target;
        let delete = matches!(target, Target::CardTrash(_));
        if on {
            p.chosen("card bead on", r, round, 1.0);
        }
        // Delete's light is red, as the window's close is.
        let (light, ink) = match (delete, on) {
            (true, _) => (Ink::Close, Ink::Primary),
            (false, true) => (Ink::Fill, Ink::Accent),
            (false, false) => (Ink::Fill, Ink::Primary),
        };
        if hover {
            p.fill("card bead hover", r, round, light, 1.0);
        }
        // Its glyph turns with the red, from what reads on the glass to what reads on it,
        // the two together never dimmer than one.
        let turned = if delete {
            app.touch.felt(target, now).hover.clamp(0.0, 1.0)
        } else {
            0.0
        };
        let at = r.center();
        p.icon_sized(
            "card bead icon",
            icon,
            at,
            t.bead_icon,
            ink,
            1.0 - turned * turned,
        );
        if turned > 0.0 {
            p.icon_sized(
                "card bead icon",
                icon,
                at,
                t.bead_icon,
                Ink::OnClose,
                turned * (2.0 - turned),
            );
        }
        // The keyboard on it: its ring, as on any control.
        if app.focus == Some(target) {
            p.focus_ring(r, round);
        }
    }
}

/// The undo toast, and the one going: taken back or run out, it goes
/// from where it was.
fn toast(p: &mut Painter<'_>, app: &App, l: &ClipsLayout, now: Timestamp) {
    let start = p.len();
    let drawn = toast_pill(p, app, l, now);
    p.present(start, Slot::Toast, drawn, &app.presence, now);
}

/// The toast: what was deleted, and the undo with its ring draining. What it is,
/// if drawn.
fn toast_pill(p: &mut Painter<'_>, app: &App, l: &ClipsLayout, now: Timestamp) -> Option<Open> {
    let tokens = p.tokens;
    let toast = app.clips.toast.as_ref()?;
    let undo = tokens.beats(tokens.motion.library.undo_beats).as_secs_f64();
    let t = (now.saturating_since(toast.at).as_secs_f64() / undo.max(1e-6)).clamp(0.0, 1.0);
    // Arrives on the common tier, leaves as its time runs out.
    let enter = glided(tokens, toast.at, now);
    let rise = if app.reduced {
        0.0
    } else {
        (1.0 - enter) * tokens.space.xl
    };
    let rect = Rect::new(l.toast.x, l.toast.y + rise, l.toast.w, l.toast.h);
    let whole = p.alpha;
    p.alpha = whole * enter;
    p.glass_item("toast", rect, tokens.shape.radius_md, Surface::Popover);
    let cy = rect.y + rect.h / 2.0;
    p.icon(
        "toast glyph",
        Icon::Trash,
        (rect.x + tokens.space.md + tokens.layout.icon / 2.0, cy),
        Ink::Secondary,
        1.0,
    );
    // Several: how many, beside the first one's picture.
    if toast.entries.len() > 1 {
        let count = toast.entries.len().to_string();
        let end = l.undo.x - tokens.space.md;
        let size = tokens.type_.body;
        let w = p.text_width(&count, size, Weight::Medium);
        let weight = Weight::Medium;
        p.text(
            "toast count",
            &count,
            size,
            weight,
            end - w,
            cy,
            Ink::Primary,
            1.0,
        );
    }
    if let Some(picture) = (toast.entries.first())
        .and_then(|e| e.thumbnail.as_ref())
        .and_then(|path| app.clips.thumbs.get(path))
        .and_then(|p| p.as_ref())
    {
        let h = rect.h - 2.0 * tokens.space.sm;
        let thumb = Rect::new(
            rect.x + tokens.space.md * 2.0 + tokens.layout.icon,
            rect.y + tokens.space.sm,
            h * 16.0 / 9.0,
            h,
        );
        let picture = picture.clone();
        p.picture(
            false,
            "toast thumb",
            thumb,
            0.0,
            tokens.shape.radius_sm,
            &picture,
            1.0,
        );
    }
    let u = Rect::new(l.undo.x, l.undo.y + rise, l.undo.w, l.undo.h);
    if app.hover == Target::Undo {
        p.fill("undo hover", u, tokens.shape.radius_sm, Ink::Fill, 1.0);
    }
    p.icon("undo", Icon::Undo, u.center(), Ink::Primary, 1.0);
    if app.focus == Some(Target::Undo) {
        p.focus_ring(u, tokens.shape.radius_sm);
    }
    // The ring drains as the undo time runs out.
    p.arc(
        "undo ring",
        u.center(),
        u.w * 0.45,
        tokens.motion.catch.ring_width * 0.8,
        1.0 - t,
        1.0,
    );
    p.alpha = whole;
    Some(Open::Toast(toast.at))
}

/// The open clip on its stage: the picture sits in the light (a lens's
/// corners, the glass's shadow, a lit rim), with the crop over it; the timeline's
/// handle grows from it.
fn player(p: &mut Painter<'_>, app: &App, opened: &Opened, l: &PlayerLayout, now: Timestamp) {
    let tokens = p.tokens;
    let t = &tokens.layout;
    let Some(entry) = app.clips.entry(&opened.id) else {
        return;
    };
    if let Some(seek) = l.theatre {
        theatre(p, app, entry, opened, (l, seek), now);
        return;
    }
    // The export page carries the picture from the editor's stage to its own,
    // and the editor's chrome leaves as it comes.
    let page = app
        .editor
        .as_ref()
        .map_or(0.0, |e| e.page_open(now).clamp(0.0, 1.0));
    let video = match &l.page {
        Some(g) if page > 0.0 => mix_rect(l.rest_video, g.video, page),
        _ => l.rest_video,
    };
    // What is round the picture goes ahead of it, a little down and out.
    let gone = opened.closing.map_or(0.0, |c| {
        leaving(tokens, c, tokens.motion.card_to_player.chrome_beats, now).1
    });
    let chrome = (1.0 - page) * (1.0 - gone);
    let (rect, presence) = player_rect(tokens, opened, video, app.reduced, now);
    let whole = p.alpha;
    p.alpha = whole * presence;
    let radius = if app.config.window.rounded {
        tokens.shape.radius_lg
    } else {
        0.0
    };
    // It lights the room round it as a screen does, under the glass.
    if let Some(lit) = app.backlight.bloom(now, tokens) {
        let lit = (lit.0, lit.1 * tokens.glass.bloom.player * (1.0 - gone));
        p.bloom(true, "player light", (rect, radius), lit, None);
    }
    // The glass goes on the way back, so only its picture lands on the card.
    let glass = opened.closing.map_or(1.0, |c| {
        1.0 - leaving(tokens, c, tokens.motion.card_to_player.close_beats, now).1
    });
    p.alpha = whole * presence * glass;
    p.shadow("player shadow", rect, radius);
    p.glass_item("player", rect, radius, Surface::Card);
    p.alpha = whole * presence;
    let rim = t.hairline * 2.0;
    let inner = Rect::new(
        rect.x + rim,
        rect.y + rim,
        rect.w - 2.0 * rim,
        rect.h - 2.0 * rim,
    );
    clip_picture(p, app, entry, opened, (inner, (radius - rim).max(0.0)), now);
    if let Some(e) = &app.editor {
        crate::editor_view::crop(p, e, inner, now);
        crate::editor_view::titles(p, app, e, inner, now);
    }
    let mark = p.mark();
    if let Some(e) = &app.editor {
        p.alpha = whole * presence * chrome;
        crate::editor_view::timeline(p, app, e, opened, l, now);
    }
    // The controls fade in once the video has landed, and go from where they were.
    let landed = glided(
        tokens,
        opened.at + crate::opening::landing(tokens),
        opened.closing.unwrap_or(now),
    );
    p.alpha = whole * presence * landed * chrome;
    head(p, app, entry, l);
    if let Some(e) = &app.editor {
        crate::editor_view::share_button(p, app, e, l.share);
        crate::editor_view::export_button(p, app, e, l.export_button, now);
    }
    transport(p, app, l, now);
    lane_heads(p, app, entry, l, now);
    // The keyboard's ring comes in and goes with them, under the chrome and any
    // menu.
    player_ring(p, app, Holder::Player, || l.targets(), |r| r);
    if gone > 0.0 && !app.reduced {
        p.shift_since(mark, tokens.motion.card_to_player.chrome_shift * gone);
    }
    if let (Some(e), Some(g)) = (&app.editor, &l.page) {
        p.alpha = whole * presence;
        let title = if entry.title.is_empty() {
            entry.game.as_str()
        } else {
            entry.title.as_str()
        };
        crate::editor_view::export_page(p, app, e, title, g, now);
    }
    p.alpha = whole;
}

/// The open clip's picture in `inner`, its corners `round`.
fn clip_picture(
    p: &mut Painter<'_>,
    app: &App,
    entry: &Entry,
    opened: &Opened,
    (inner, round): (Rect, f64),
    now: Timestamp,
) {
    let tokens = p.tokens;
    // The thumbnail until the first picture has come over it.
    let come = crate::opening::shown(app.pictured, now, tokens);
    let thumbnail = entry
        .thumbnail
        .as_ref()
        .and_then(|path| app.clips.thumbs.get(path))
        .and_then(Option::as_ref)
        .filter(|_| app.player_frame.is_none() || come < 1.0);
    // In a gap of the edit there is no picture. A dip or a fade takes it toward
    // the gap's look; a dissolve lays the crossing piece over it.
    let look = app.look(now);
    let clear = 1.0 - f64::from(look.black);
    let part = app.editor.as_ref().map_or(WHOLE, Editor::shown_part);
    let whole = std::mem::replace(&mut p.uv, part);
    if !app.in_gap(now) {
        // Over nothing to come over, the first picture is there at once.
        let come = if thumbnail.is_some() { come } else { 1.0 };
        if let Some(picture) = thumbnail {
            p.picture(false, "video", inner, 0.0, round, picture, clear);
        }
        if let Some(picture) = app.player_frame.as_ref().filter(|_| come > 0.0) {
            p.picture(false, "video", inner, 0.0, round, picture, clear * come);
        }
        if let (Some(with), Some(other)) = (look.with, app.other_frame.as_ref()) {
            p.picture(
                false,
                "video crossing",
                inner,
                0.0,
                round,
                other,
                clear * f64::from(with.weight),
            );
        }
        // While it waits, and as its picture comes over it.
        if opened.closing.is_none() && (app.opening || app.player_frame.is_some()) {
            let since = now.saturating_since(opened.at);
            waiting_ring(p, app, inner, since, 1.0 - come);
        }
    }
    p.uv = whole;
}

/// The open clip full screen: its picture on black, and its controls over its foot as
/// far as they show.
fn theatre(
    p: &mut Painter<'_>,
    app: &App,
    entry: &Entry,
    opened: &Opened,
    (l, seek): (&PlayerLayout, Rect),
    now: Timestamp,
) {
    p.fill("theatre", l.area, 0.0, Ink::Theatre, 1.0);
    clip_picture(p, app, entry, opened, (l.video, 0.0), now);
    if let Some(e) = &app.editor {
        crate::editor_view::titles(p, app, e, l.video, now);
    }
    let shown = app.controls.shown(now);
    if shown <= 0.0 {
        return;
    }
    let whole = p.alpha;
    p.alpha = whole * shown;
    let radius = l.handle.h / 2.0;
    p.shadow("theatre shadow", l.handle, radius);
    p.glass_item("theatre bar", l.handle, radius, Surface::Popover);
    transport(p, app, l, now);
    let t = &app.playback.transport;
    let along = t.position(now).as_secs_f64() / t.duration.as_secs_f64().max(1e-6);
    let grip = crate::view::Grip::of(app, Target::Seek(0.0), now);
    p.slider(seek, along.clamp(0.0, 1.0), Reads::Live, grip);
    player_ring(p, app, Holder::Player, || l.targets(), |r| r);
    p.alpha = whole;
}

/// The ring that turns over a clip whose first picture is long in coming, `k` of
/// it; with reduced motion it only fades.
fn waiting_ring(p: &mut Painter<'_>, app: &App, picture: Rect, since: Duration, k: f64) {
    let tokens = p.tokens;
    let k = k * crate::opening::ring(since, tokens);
    if k <= 0.0 {
        return;
    }
    let (x, y) = picture.center();
    let side = tokens.layout.row;
    let r = Rect::centered(x, y, side, side);
    let turn = tokens.beats(tokens.motion.card_to_player.turn_beats);
    let turn = if app.reduced {
        0.0
    } else {
        (since.as_secs_f64() / turn.as_secs_f64().max(1e-6)).fract()
    };
    let whole = p.alpha;
    p.alpha = whole * k;
    let scrim = tokens.look.scrim;
    p.fill("waiting", r, side / 2.0, Ink::Background, scrim);
    p.rim("waiting ring", r, side / 2.0, turn, 1.0, turn, 1.0);
    p.alpha = whole;
}

/// `a` carried `k` of the way to `b`.
fn mix_rect(a: Rect, b: Rect, k: f64) -> Rect {
    let at = |x: f64, y: f64| x + (y - x) * k;
    Rect::new(at(a.x, b.x), at(a.y, b.y), at(a.w, b.w), at(a.h, b.h))
}

/// The head row, on the open sky: the title (the game's name stands in until it
/// has one), the star, the tags and a new one; delete and close at the right.
///
/// The title rests on a line of light, so it reads as a name that can be changed.
/// Under the pointer a field's well comes round it and the line takes
/// the accent; pressed (or F2), it is typed in place, the line lit whole.
fn head(p: &mut Painter<'_>, app: &App, entry: &Entry, l: &PlayerLayout) {
    let tokens = p.tokens;
    let (s, look) = (&tokens.space, &tokens.look);
    let typing_title = app.clips.field == Some(Field::Title);
    let hover = app.hover == Target::Title;
    let size = tokens.type_.title;
    let (shown, weight) = if typing_title {
        (app.clips.draft.as_str(), Weight::SemiBold)
    } else if entry.title.is_empty() {
        (entry.game.as_str(), Weight::Medium)
    } else {
        (entry.title.as_str(), Weight::SemiBold)
    };
    let room = (l.title.w - 2.0 * s.sm).max(0.0);
    let text_w = p.text_width(shown, size, weight).min(room);
    // The well hugs the name, with room for a short one to be typed.
    let well_w = (text_w + 2.0 * s.sm)
        .max(tokens.layout.export_button)
        .min(l.title.w);
    let well = Rect::new(l.title.x, l.title.y, well_w, l.title.h);
    if typing_title || hover {
        // Typed, the well deepens as a hovered control does; under the pointer it
        // only comes round the name.
        let fill = if typing_title { look.hover } else { 1.0 };
        p.fill("title field", well, tokens.shape.radius_sm, Ink::Fill, fill);
    }
    let cy = l.title.y + l.title.h / 2.0;
    let line_y = cy + size * tokens.type_.line / 2.0;
    let x0 = l.title.x + s.sm;
    let (x1, ink, strength) = if typing_title {
        (well.x + well.w - s.sm, Ink::Accent, 1.0)
    } else if hover {
        (x0 + text_w, Ink::Accent, look.chosen_edge)
    } else {
        (x0 + text_w, Ink::Primary, look.rename_line)
    };
    p.line("title line", (x0, line_y), (x1, line_y), ink, strength);
    let fresh = typing_title && app.clips.draft_fresh;
    if fresh {
        p.chosen_text("title chosen", x0, cy, text_w, size);
    }
    if typing_title && !fresh {
        // Typed in, its end shows, by the caret.
        let w = p.text_tail(
            "title",
            shown,
            size,
            weight,
            x0,
            cy,
            room - 2.0 * tokens.layout.hairline,
            Ink::Primary,
        );
        let x = l.title.x + s.sm + w + 1.0;
        p.line(
            "caret",
            (x, cy - tokens.type_.title * 0.6),
            (x, cy + tokens.type_.title * 0.6),
            Ink::Accent,
            1.0,
        );
    } else {
        // On the sky only primary ink keeps its contrast (sky.rs): the game's
        // name stands in at the same ink, a lighter weight.
        p.text_within(
            "title",
            shown,
            size,
            weight,
            x0,
            cy,
            room,
            Ink::Primary,
            1.0,
        );
    }
    p.chip(l.star, entry.favorite, app.hover == Target::ClipStar);
    p.icon(
        "clip star",
        if entry.favorite {
            Icon::Starred
        } else {
            Icon::Star
        },
        l.star.center(),
        if entry.favorite {
            Ink::Accent
        } else {
            Ink::Primary
        },
        1.0,
    );
    for (i, r) in &l.tags {
        let Some(tag) = entry.tags.get(*i) else {
            continue;
        };
        // A tag is content, not a button: a quiet tint, no line. Under the hand it
        // shows what a press does, over its end; its words stay where they are.
        let hover = app.hover == Target::Tag(*i);
        p.fill("tag", *r, tokens.shape.radius_sm, Ink::Fill, 1.0);
        if hover {
            p.fill("tag hover", *r, tokens.shape.radius_sm, Ink::Fill, 1.0);
        }
        let (size, weight, cy) = (tokens.type_.body, Weight::Medium, r.y + r.h / 2.0);
        let room = r.w - 2.0 * s.sm;
        let x = r.x + s.sm + ((room - p.text_width(tag, size, weight)) / 2.0).max(0.0);
        let glyph = tokens.layout.fact_icon;
        let end = r.x + r.w - s.sm - if hover { glyph } else { 0.0 };
        p.text_within("tag", tag, size, weight, x, cy, end - x, Ink::Primary, 1.0);
        if hover {
            let at = (r.x + r.w - s.xs - glyph / 2.0, cy);
            p.icon_sized("tag remove", Icon::Close, at, glyph, Ink::Secondary, 1.0);
        }
    }
    let typing_tag = app.clips.field == Some(Field::Tag);
    p.chip(l.add_tag, typing_tag, app.hover == Target::AddTag);
    if let Some(r) = l.tag_draft {
        // On the title field's well, its line lit whole.
        let round = tokens.shape.radius_sm;
        p.fill("tag field", r, round, Ink::Fill, look.hover);
        draft(p, "tag draft", &app.clips.draft, r);
    }
    p.icon(
        "add tag",
        Icon::Tag,
        l.add_tag.center(),
        if typing_tag {
            Ink::Accent
        } else {
            Ink::Primary
        },
        1.0,
    );
    for (r, target, icon, id) in [
        (l.trash, Target::ClipTrash, Icon::Trash, "clip trash"),
        (l.close, Target::PlayerClose, Icon::Close, "player close"),
    ] {
        if app.hover == target {
            p.fill("head hover", r, tokens.shape.radius_sm, Ink::Fill, 1.0);
        }
        p.icon(id, icon, r.center(), Ink::Primary, 1.0);
    }
}

/// Text being typed in `r`: its line lit whole, the caret after it.
fn draft(p: &mut Painter<'_>, id: &'static str, text: &str, r: Rect) {
    let tokens = p.tokens;
    let (s, hairline) = (&tokens.space, tokens.layout.hairline);
    let (size, y) = (tokens.type_.body, r.y + r.h / 2.0);
    let (x0, x1) = (r.x + s.sm, r.x + r.w - s.sm);
    let line_y = y + size * tokens.type_.line / 2.0;
    p.line("tag line", (x0, line_y), (x1, line_y), Ink::Accent, 1.0);
    let room = x1 - x0 - 2.0 * hairline;
    let w = p.text_tail(id, text, size, Weight::Medium, x0, y, room, Ink::Primary);
    let (x, half) = (x0 + w + hairline, size * 0.6);
    p.line("caret", (x, y - half), (x, y + half), Ink::Accent, 1.0);
}

/// The shape or size being typed, in glass over Smart Scale.
pub(crate) fn shape_draft(p: &mut Painter<'_>, app: &App, r: Rect) {
    let round = p.tokens.shape.radius_lg;
    p.glass_item("shape field", r, round, Surface::Menu);
    let inset = p.tokens.space.xs;
    let inner = Rect::new(r.x + inset, r.y, r.w - 2.0 * inset, r.h);
    draft(p, "shape draft", &app.clips.draft, inner);
}

/// The handle's bar: play and the time at its left; the tools and the speed at
/// its right.
fn transport(p: &mut Painter<'_>, app: &App, l: &PlayerLayout, now: Timestamp) {
    let tokens = p.tokens;
    let s = &tokens.space;
    let transport = &app.playback.transport;
    let position_ms = u64::try_from(transport.position(now).as_millis()).unwrap_or(0);
    let duration_ms = u64::try_from(transport.duration.as_millis()).unwrap_or(0);
    p.chip(l.play, false, app.hover == Target::PlayPause);
    p.icon(
        "play",
        if transport.playing {
            Icon::Pause
        } else {
            Icon::Play
        },
        l.play.center(),
        Ink::Primary,
        1.0,
    );
    let (at, of) = (
        length_text(position_ms),
        format!(" / {}", length_text(duration_ms)),
    );
    // What is heard: the speaker silences it, the slider sets it.
    let off = app.listening() <= 0.0;
    p.chip(l.listen_mute, false, app.hover == Target::ListenMute);
    p.icon(
        "listen",
        if off { Icon::Silent } else { Icon::Speaker },
        l.listen_mute.center(),
        Ink::Secondary,
        1.0,
    );
    let level = f64::from(app.config.sound.listen.get());
    // Silenced, it still sets what will be heard: inactive.
    p.slider(
        l.listen,
        level,
        Reads::unless(!app.listen_muted, Reads::Inactive),
        crate::view::Grip::of(app, Target::Listen(0.0), now),
    );
    // Where it is, then how long, in even figures so neither shifts as it plays.
    let x = l.listen.x + l.listen.w + tokens.layout.handle + s.md;
    let cy = l.play.y + l.play.h / 2.0;
    let size = tokens.type_.label;
    let w = p.text("time", &at, size, Weight::Mono, x, cy, Ink::Primary, 1.0);
    p.text(
        "length",
        &of,
        size,
        Weight::Mono,
        x + w,
        cy,
        Ink::Secondary,
        1.0,
    );
    if let Some(e) = &app.editor {
        crate::editor_view::tools(p, app, e, l);
    }
    let fast = transport.speed != 1.0;
    let open = app
        .menu
        .is_some_and(|m| m.field == crate::field::Field::Speed);
    p.chip(l.speed, fast || open, app.hover == Target::Speed);
    let speed = speed_text((f64::from(transport.speed) * 100.0).round() as u64);
    p.centered(
        "speed",
        &speed,
        l.speed,
        if fast { Ink::Accent } else { Ink::Primary },
    );
    // Full screen, the row's last as in every player.
    let full = app.full == Some(crate::app::Full::Clip);
    p.chip(l.full, false, app.hover == Target::FullScreen);
    p.icon(
        "full screen",
        if full { Icon::Contract } else { Icon::Expand },
        l.full.center(),
        Ink::Secondary,
        1.0,
    );
}

/// The selected piece's speed and pitch at the film's head. A step that
/// cannot be taken is dim; so is the pitch at recorded speed, where it changes
/// nothing.
fn piece_controls(p: &mut Painter<'_>, app: &App, l: &PlayerLayout) {
    let tokens = p.tokens;
    let Some(spot) = l.piece else {
        return;
    };
    let Some(piece) = app
        .editor
        .as_ref()
        .and_then(|e| e.selection().and_then(|i| e.edits().pieces.get(i).copied()))
    else {
        return;
    };
    let pct = piece.speed();
    let dim = |on: bool| if on { 1.0 } else { tokens.look.disabled };
    // A step that cannot go further is disabled: faded, and no wash;
    // the hover is never on one.
    let can = |target: Target| crate::able::can(app, target);
    let (slower, faster) = (
        can(Target::PieceSpeed(false)),
        can(Target::PieceSpeed(true)),
    );
    let washed = |target: Target| app.hover == target;
    p.chip(spot.slower, false, washed(Target::PieceSpeed(false)));
    p.icon(
        "slower",
        Icon::Minus,
        spot.slower.center(),
        Ink::Secondary,
        dim(slower),
    );
    let changed = !piece.is_recorded_speed();
    p.chip(spot.speed, changed, app.hover == Target::PieceSpeedReset);
    p.centered(
        "piece speed",
        &speed_text(pct),
        spot.speed,
        if changed { Ink::Accent } else { Ink::Primary },
    );
    p.chip(spot.faster, false, washed(Target::PieceSpeed(true)));
    p.icon(
        "faster",
        Icon::Plus,
        spot.faster.center(),
        Ink::Secondary,
        dim(faster),
    );
    // Lit while it keeps the pitch of a piece at another speed.
    let kept = piece.keep_pitch && changed;
    p.chip(spot.pitch, kept, washed(Target::PiecePitch));
    let ink = if kept { Ink::Accent } else { Ink::Secondary };
    let room = spot.pitch.w - 2.0 * tokens.space.sm;
    let w = p
        .text_width(strings::PITCH, tokens.type_.label, Weight::Regular)
        .min(room);
    p.text_within(
        "pitch",
        strings::PITCH,
        tokens.type_.label,
        Weight::Regular,
        spot.pitch.x + (spot.pitch.w - w) / 2.0,
        spot.pitch.y + spot.pitch.h / 2.0,
        room,
        ink,
        dim(can(Target::PiecePitch)),
    );
}

/// The selected title's size, smaller and bigger, at the titles' lane's head;
/// dim at either end of the sizes.
fn title_controls(p: &mut Painter<'_>, app: &App, l: &PlayerLayout) {
    let tokens = p.tokens;
    let Some((smaller, bigger)) = l.title_size else {
        return;
    };
    let dim = |on: bool| if on { 1.0 } else { tokens.look.disabled };
    // At an end of the sizes, disabled: faded, and no wash.
    let can = |bigger: bool| crate::able::can(app, Target::TitleSize(bigger));
    let washed = |bigger: bool| app.hover == Target::TitleSize(bigger);
    p.chip(smaller, false, washed(false));
    p.icon(
        "smaller",
        Icon::Minus,
        smaller.center(),
        Ink::Secondary,
        dim(can(false)),
    );
    p.chip(bigger, false, washed(true));
    p.icon(
        "bigger",
        Icon::Plus,
        bigger.center(),
        Ink::Secondary,
        dim(can(true)),
    );
}

/// Each lane's head: the track's glyph and name, mute, solo and its
/// volume. With the editor, mute and volume are the export's; solo only
/// listens.
fn lane_heads(p: &mut Painter<'_>, app: &App, entry: &Entry, l: &PlayerLayout, now: Timestamp) {
    let tokens = p.tokens;
    let t = &tokens.layout;
    let s = &tokens.space;
    let mixer = &app.playback.mix;
    // The picture's lane is headed by its glyph, in line with the tracks'.
    p.icon(
        "film role",
        Icon::Video,
        (
            l.handle.x + t.inset + t.icon / 2.0,
            l.film.y + l.film.h / 2.0,
        ),
        Ink::Secondary,
        1.0,
    );
    piece_controls(p, app, l);
    // The titles' lane likewise.
    if l.titles_lane.w > 0.0 {
        p.icon(
            "titles role",
            Icon::Text,
            (
                l.handle.x + t.inset + t.icon / 2.0,
                l.titles_lane.y + l.titles_lane.h / 2.0,
            ),
            Ink::Secondary,
            1.0,
        );
    }
    title_controls(p, app, l);
    for (i, (track, spot)) in entry.tracks.iter().zip(&l.tracks).enumerate() {
        if track.derived || spot.row.w <= 0.0 {
            continue;
        }
        let mix = track_mix(app, i);
        // Unheard, a lane still takes its mute, solo and volume: inactive, whole in
        // secondary ink.
        let audible = !mix.muted && mixer.solo.is_none_or(|s| s == i);
        let reads = Reads::unless(audible, Reads::Inactive);
        let cy = spot.row.y + spot.row.h / 2.0;
        // With the editor, the glyph takes its lane's light.
        let ink = if app.editor.is_some() {
            crate::editor_view::track_ink(track.role)
        } else {
            Ink::Secondary
        };
        let (ink, strength) = reads.ink(ink, tokens);
        p.icon(
            "track role",
            role_icon(track.role),
            (spot.row.x + t.icon / 2.0, cy),
            ink,
            strength,
        );
        let name_x = spot.row.x + t.icon + s.sm;
        let (ink, strength) = reads.ink(Ink::Primary, tokens);
        p.text_within(
            "track name",
            &track.name,
            tokens.type_.label,
            Weight::Regular,
            name_x,
            cy,
            spot.mute.x - s.sm - name_x,
            ink,
            strength,
        );
        // Muted reads as in Studio, in red: lit in the accent is on.
        p.chip(spot.mute, false, app.hover == Target::Mute(i));
        p.icon(
            "mute",
            if mix.muted {
                Icon::Silent
            } else {
                Icon::Speaker
            },
            spot.mute.center(),
            if mix.muted {
                Ink::Close
            } else {
                Ink::Secondary
            },
            1.0,
        );
        let solo = mixer.solo == Some(i);
        p.chip(spot.solo, solo, app.hover == Target::Solo(i));
        p.icon(
            "solo",
            Icon::Solo,
            spot.solo.center(),
            if solo { Ink::Accent } else { Ink::Secondary },
            1.0,
        );
        let grip = crate::view::Grip::of(app, Target::Volume(i, 0.0), now);
        p.slider(spot.volume, f64::from(mix.volume), reads, grip);
    }
}

/// The part of a picture `picture` px big that fills a place `place` big without
/// stretching: its middle, cut to the place's shape, as `[u0, v0, u1,
/// v1]`. A picture of the place's shape is whole.
fn cover_uv(place: (f64, f64), picture: (u32, u32)) -> [f64; 4] {
    let (w, h) = place;
    let (pw, ph) = (f64::from(picture.0), f64::from(picture.1));
    if w <= 0.0 || h <= 0.0 || pw <= 0.0 || ph <= 0.0 {
        return glint_ui::scene::WHOLE;
    }
    // Widths per height: the picture's over the place's.
    let k = (pw / ph) / (w / h);
    if k > 1.0 {
        let u = (1.0 - 1.0 / k) / 2.0;
        [u, 0.0, 1.0 - u, 1.0]
    } else {
        let v = (1.0 - k) / 2.0;
        [0.0, v, 1.0, 1.0 - v]
    }
}

#[cfg(test)]
mod tests {
    use super::{cover_uv, when};

    #[test]
    fn a_card_s_picture_is_cut_to_its_shape_never_stretched() {
        let card = (320.0, 180.0);
        assert_eq!(cover_uv(card, (480, 270)), [0.0, 0.0, 1.0, 1.0]);
        // An ultrawide shows its middle: the sides go.
        let [u0, v0, u1, v1] = cover_uv(card, (480, 200));
        let shown = (u1 - u0) * 480.0 / ((v1 - v0) * 200.0);
        assert!((shown - 16.0 / 9.0).abs() < 1e-9, "{shown}");
        assert!((u0 - (1.0 - u1)).abs() < 1e-12 && u0 > 0.0);
        assert_eq!((v0, v1), (0.0, 1.0));
        // A 4:3 one shows its middle: the top and foot go.
        let [u0, v0, u1, v1] = cover_uv(card, (360, 270));
        let shown = (u1 - u0) * 360.0 / ((v1 - v0) * 270.0);
        assert!((shown - 16.0 / 9.0).abs() < 1e-9, "{shown}");
        assert_eq!((u0, u1), (0.0, 1.0));
        assert!(v0 > 0.0 && (v0 - (1.0 - v1)).abs() < 1e-12);
        // Nothing to cut: whole.
        assert_eq!(cover_uv((0.0, 0.0), (480, 270)), [0.0, 0.0, 1.0, 1.0]);
        assert_eq!(cover_uv(card, (0, 0)), [0.0, 0.0, 1.0, 1.0]);
    }

    #[test]
    fn a_card_says_when_as_people_do() {
        let (today, yesterday) = ("2026-12-09", "2026-12-08");
        assert_eq!(
            when("2026-12-09T16:32:05", today, yesterday),
            "Today · 4:32 PM"
        );
        assert_eq!(
            when("2026-12-08T00:05:00", today, yesterday),
            "Yesterday · 12:05 AM"
        );
        assert_eq!(
            when("2026-12-01T12:00:00", today, yesterday),
            "Dec 1 · 12:00 PM"
        );
        assert_eq!(
            when("2025-03-14T09:07:00", today, yesterday),
            "Mar 14 2025 · 9:07 AM"
        );
        assert_eq!(when("2026-12-01", today, yesterday), "Dec 1");
        assert_eq!(when("", today, yesterday), "");
    }
}
