//! The clip editor in the app: keys, clicks, drags and the wheel
//! on the timeline, the picture and the panel, and the service's news of an export.
//! Every edit goes through [`Editor`]: one undo step, saved beside the clip; then
//! the transport, the mix and the player follow ([`App::edits_changed`]).

use std::path::{Path, PathBuf};
use std::time::Duration;

use glint_core::clock::Timestamp;
use glint_core::edits::{Aspect, Blend, EditList, Fill, Grid, Look, TITLE_US, Title, Transition};
use glint_core::ipc::{Failure, Request, Response, Status};
use glint_core::layout::ClipPaths;
use glint_core::library::{ClipId, path_of};
use glint_core::media::Codec;
use glint_core::presets::{Output, Preset};
use glint_core::tokens::Tokens;
use glint_player::TrackMix;
use glint_ui::motion::GlintKind;
use glint_ui::motions::EXPORT_CUE;
use glint_ui::scene::Picture;

use super::{App, Cmd, Key, Mods, Playing, Setup, Tab, cue};
use crate::clips::Field;
use crate::editor::{
    Drag, Editor, Export, Feed, Heard, Loaded, Sending, TitleDraft, Tool, Trip, ZOOM_STEP,
};
use crate::view::{Layout, Target};

/// Rows of scroll one wheel notch makes (the shell turns a notch into this many).
pub const WHEEL_ROWS: f64 = 3.0;

/// How far ahead of a dissolve the second decoder is sent to where it starts, µs:
/// enough for a seek and its first pictures.
const OTHER_PREROLL_US: u64 = 1_000_000;

/// The least change in a fade worth telling the player: half a percent.
const FADE_STEP: f32 = 0.005;

/// Edits that could not be written are sent again after this long, then after twice as
/// long each time.
const AGAIN_FIRST: Duration = Duration::from_secs(1);
/// And at least this often: their drive may be back any time.
const AGAIN_MOST: Duration = Duration::from_secs(60);

/// A clip's edits on their way to the file beside it, the newest.
#[derive(Clone, Debug)]
pub(super) struct Saving {
    /// Sent, their answer not back yet.
    pub(super) asked: u32,
    pub(super) edits: EditList,
    /// They could not be written: when they are sent again, and how long that waited.
    again: Option<(Timestamp, Duration)>,
}

/// A duration in µs.
pub fn us(d: Duration) -> u64 {
    u64::try_from(d.as_micros()).unwrap_or(u64::MAX)
}

impl App {
    /// Where in the clip the player should be at `now`: the timeline's place,
    /// mapped into the clip (the decoder runs in clip time).
    pub fn source_position(&self, now: Timestamp) -> Duration {
        let at = self.playback.transport.position(now);
        self.editor.as_ref().map_or(at, |e| e.feed(at).source())
    }

    /// The timeline shows a gap at `now`: the picture is black. Its end is no
    /// gap: there the last piece's last picture holds, as a player stopped at the
    /// end shows its last frame.
    pub fn in_gap(&self, now: Timestamp) -> bool {
        let at = self.playback.transport.position(now);
        self.editor
            .as_ref()
            .is_some_and(|e| matches!(e.feed(at), Feed::Gap { .. }))
    }

    pub(super) fn clip_path(&self, id: &str) -> Option<PathBuf> {
        path_of(Path::new(&self.clips.index.root), id)
    }

    /// The editor for the clip just opened: its edits, peaks and filmstrip are read.
    pub(super) fn open_editor(&mut self, video: &Path) -> Vec<Cmd> {
        let Some(e) = self.editor.as_mut() else {
            return Vec::new();
        };
        e.film_from = Some(video.to_path_buf());
        vec![
            Cmd::LoadEditor {
                id: e.id.clone(),
                video: video.to_path_buf(),
            },
            // Read each time, so an edit to the file shows without a restart.
            Cmd::LoadPresets,
        ]
    }

    /// The open clip's edits could not be read, its drive away perhaps: they are read
    /// once more. Nothing is asked for while they are on their way.
    pub(super) fn read_again(&mut self) -> Option<Cmd> {
        let e = self.editor.as_ref().filter(|e| e.locked && !e.reading)?;
        let video = self.clip_path(&e.id)?;
        let e = self.editor.as_mut()?;
        e.reading = true;
        let id = e.id.clone();
        Some(Cmd::LoadEditor { id, video })
    }

    /// What the shell read for the open clip. Only the first that could be read counts:
    /// the same clip opened twice in a row is read twice, and it may be edited by the
    /// second. The tools used meanwhile then act.
    pub(super) fn take_loaded(&mut self, loaded: Loaded, now: Timestamp) -> Vec<Cmd> {
        let shown = self.clip_shown();
        let Some(e) = self
            .editor
            .as_mut()
            .filter(|e| e.id == loaded.id && (!e.loaded || e.locked))
        else {
            return Vec::new();
        };
        e.reading = false;
        if e.locked && loaded.edits.is_err() {
            return Vec::new();
        }
        e.peaks = loaded.peaks;
        e.webcam_frame = loaded.webcam;
        // The library knew no length, so nothing could play: it does from here, while
        // it is on screen.
        if let Some(entry) = loaded.measured.filter(|_| e.source_us == 0) {
            e.measure(entry);
            let tracks = e.measured.as_ref().map_or(&[][..], |m| &m.tracks);
            self.playback = self.playback.next(e.duration(), tracks.len());
            for (mix, track) in self.playback.mix.tracks.iter_mut().zip(tracks) {
                mix.derived = track.derived;
            }
            if shown {
                self.playback.transport.play(now);
                if self.opening {
                    self.playback.transport.hold(now);
                }
            }
        }
        let saved = e.newer.take().map_or(loaded.edits, |newer| Ok(Some(newer)));
        e.take_saved(saved);
        let early = std::mem::take(&mut e.early);
        self.keep_measured();
        let mut out = self.edits_changed(now);
        for (tool, t) in early {
            out.extend(self.tool_at(tool, t, now));
        }
        out
    }

    /// The open clip's entry has what its own file said of it, where the library, as
    /// just read, knows no length.
    pub(super) fn keep_measured(&mut self) {
        let Some(m) = self.editor.as_ref().and_then(|e| e.measured.as_ref()) else {
            return;
        };
        let bare = |x: &&mut glint_core::library::Entry| x.id == m.id && x.duration_ms == 0;
        if let Some(entry) = self.clips.index.entries.iter_mut().find(bare) {
            entry.duration_ms = m.duration_ms;
            entry.codec = m.codec;
            (entry.width, entry.height, entry.fps) = (m.width, m.height, m.fps);
            entry.tracks.clone_from(&m.tracks);
        }
    }

    /// The open clip's picture stretched to `to`, or as recorded.
    fn stretch(&mut self, to: Option<Fill>, now: Timestamp) -> Vec<Cmd> {
        let Some(save) = self.editor.as_mut().and_then(|e| e.stretch(to)) else {
            return vec![Cmd::Cue(cue::FAILED)];
        };
        let mut out = vec![Cmd::Ask(save), Cmd::Cue(cue::SELECT)];
        out.extend(self.edits_changed(now));
        out
    }

    /// A shape chosen in Smart Scale's menu, the one it has turning it off; `None`
    /// types one, or a size, over the size the picture has.
    fn choose_fill(&mut self, to: Option<Fill>, now: Timestamp) -> Vec<Cmd> {
        let Some(e) = &self.editor else {
            return Vec::new();
        };
        let (on, (w, h)) = (e.filled(), e.frame());
        if to.is_some() {
            return self.stretch(to.filter(|to| on != Some(*to)), now);
        }
        self.clips.type_in(Field::Shape);
        self.clips.draft = on.unwrap_or(Fill::Size(w, h)).to_string();
        self.clips.draft_fresh = true;
        vec![Cmd::Cue(cue::SELECT)]
    }

    /// The text typed for a clip is kept: its name or its tag is sent, or its picture is
    /// stretched to the shape or size typed. One left as it came up changes nothing.
    pub(super) fn keep_clip_text(&mut self, now: Timestamp) -> Vec<Cmd> {
        if self.clips.field != Some(Field::Shape) {
            let dos = self.clips.commit();
            return self.run(dos);
        }
        let to = Fill::parse(&self.clips.draft);
        let typed = !self.clips.draft_fresh && !self.clips.draft.is_empty();
        self.clips.cancel();
        match to {
            _ if !typed => Vec::new(),
            Some(to) => self.stretch(Some(to), now),
            None => vec![Cmd::Cue(cue::FAILED)],
        }
    }

    /// A filmstrip picture of `from` (a video file) at `at_us` in it, with its black
    /// bars.
    pub(super) fn take_film(
        &mut self,
        from: &Path,
        at_us: u64,
        picture: Picture,
        bars: (f64, f64),
    ) {
        let Some(e) = self.editor.as_mut() else {
            return;
        };
        if e.film_from.as_deref() != Some(from) {
            return;
        }
        if !e.showing_webcam {
            let (x, y) = e.bars.unwrap_or(bars);
            e.bars = Some((x.min(bars.0), y.min(bars.1)));
        }
        let i = e.film.partition_point(|(t, _)| *t < at_us);
        match e.film.get_mut(i) {
            Some((t, p)) if *t == at_us => *p = picture,
            _ => e.film.insert(i, (at_us, picture)),
        }
    }

    /// After any change to the edits: the transport runs over the new timeline,
    /// the mix and the pictures follow the edit, and an export that finished no
    /// longer stands for it.
    pub(super) fn edits_changed(&mut self, now: Timestamp) -> Vec<Cmd> {
        let Some(e) = self.editor.as_mut() else {
            return Vec::new();
        };
        if e.export.is_some_and(|x| x.done_at.is_some() || x.failed) {
            e.export = None;
        }
        let t = &mut self.playback.transport;
        let at = t.position(now);
        t.duration = e.duration();
        t.seek(at.min(t.duration), now);
        for (i, mix) in self.playback.mix.tracks.iter_mut().enumerate() {
            let edit = e.edits().track(i);
            *mix = TrackMix {
                volume: edit.volume.min(1.0),
                muted: !edit.on,
                derived: mix.derived,
            };
        }
        let mut out = Vec::new();
        let webcam = e.edits().webcam && e.webcam_frame.is_some();
        if webcam != e.showing_webcam {
            e.showing_webcam = webcam;
            let id = e.id.clone();
            let tracks = self.playback.mix.tracks.len();
            if let Some(video) = self.clip_path(&id) {
                let pictures = if webcam {
                    ClipPaths::for_video(&video).webcam
                } else {
                    video.clone()
                };
                if let Some(e) = self.editor.as_mut() {
                    e.film.clear();
                    e.film_from = Some(pictures.clone());
                    // Both decoders open again: a dissolve's second is sent to its
                    // place again.
                    e.other_synced = None;
                }
                self.other_frame = None;
                // One still opening waits for these pictures, not the clip's own.
                if self.opening {
                    self.player_frame = None;
                }
                out.push(Cmd::Player(Playing::Open {
                    path: video,
                    tracks,
                    pictures: webcam.then(|| pictures.clone()),
                }));
                // One still opening has its film read as it sets off.
                if !self.opening {
                    out.push(Cmd::LoadFilm { video: pictures });
                }
            }
        }
        out.push(self.gains());
        out.push(self.sync(now));
        out
    }

    /// The open clip in a new player, the one before gone: at the same place, as
    /// loud, playing on if it was. Its thumbnail shows until the first picture.
    pub(super) fn play_anew(&mut self, now: Timestamp) -> Vec<Cmd> {
        // One still opening goes on standing at its start until it can be seen.
        if !self.opening {
            self.playback.transport.let_go(now);
        }
        self.player_frame = None;
        self.other_frame = None;
        let Some(e) = self.editor.as_mut() else {
            return Vec::new();
        };
        // The new one has been told nothing.
        e.synced = None;
        e.other_synced = None;
        e.faded = (1.0, 0.0);
        let (id, webcam) = (e.id.clone(), e.showing_webcam);
        // Its film was read with the GPU too, and may have been cut short.
        let film = e.film_from.clone().filter(|_| !self.opening);
        let film = film.map(|video| Cmd::LoadFilm { video });
        let Some(path) = self.clip_path(&id) else {
            return Vec::new();
        };
        let pictures = webcam.then(|| ClipPaths::for_video(&path).webcam);
        let tracks = self.playback.mix.tracks.len();
        let open = Playing::Open {
            path,
            tracks,
            pictures,
        };
        let mut out = vec![Cmd::Player(open), self.gains(), self.sync(now)];
        out.extend(film);
        out
    }

    /// Changes the edits with `change`, with `cue`: one undo step, saved.
    fn edit(
        &mut self,
        now: Timestamp,
        cue: &'static str,
        change: impl FnOnce(&mut EditList, Grid) -> bool,
    ) -> Vec<Cmd> {
        let Some(save) = self.editor.as_mut().and_then(|e| e.change(change)) else {
            return Vec::new();
        };
        let mut out = vec![Cmd::Ask(save), Cmd::Cue(cue)];
        out.extend(self.edits_changed(now));
        out
    }

    /// The playhead goes to `at` along the whole clip, 0 to 1.
    pub(super) fn seek_along(&mut self, at: f32, now: Timestamp) -> Cmd {
        let to = self.playback.transport.duration.mul_f32(at);
        self.playhead_to(us(to), now)
    }

    /// Moves the playhead to timeline `t` and tells the player.
    fn playhead_to(&mut self, t: u64, now: Timestamp) -> Cmd {
        self.playback.transport.seek(Duration::from_micros(t), now);
        let held = self.pressed.is_some();
        if let Some(e) = self.editor.as_mut() {
            e.at_us = t;
            // The hand brings its own way; the keys bring the view along.
            if !held {
                e.follow(t);
            }
        }
        self.sync(now)
    }

    /// The playhead's timeline time, on the frame grid.
    fn playhead(&self, now: Timestamp) -> Option<u64> {
        let e = self.editor.as_ref()?;
        Some(e.grid.snap(us(self.playback.transport.position(now))))
    }

    /// A tool, from its key or its button, at the playhead.
    pub(super) fn tool(&mut self, tool: Tool, now: Timestamp) -> Vec<Cmd> {
        self.playhead(now)
            .map_or_else(Vec::new, |t| self.tool_at(tool, t, now))
    }

    /// A tool at timeline `t`. While the clip's saved edits are still being read it
    /// waits for them; over ones that cannot be read, the failed cue, and they are
    /// read again for the next.
    fn tool_at(&mut self, tool: Tool, t: u64, now: Timestamp) -> Vec<Cmd> {
        if let Some(e) = self.editor.as_mut().filter(|_| tool != Tool::Snap) {
            if e.locked {
                let mut out = vec![Cmd::Cue(cue::FAILED)];
                out.extend(self.read_again());
                return out;
            }
            if !e.loaded {
                e.early.push((tool, t));
                return Vec::new();
            }
        }
        match tool {
            Tool::Undo | Tool::Redo => {
                let Some(e) = self.editor.as_mut() else {
                    return Vec::new();
                };
                let save = if tool == Tool::Redo {
                    e.redo()
                } else {
                    e.undo()
                };
                let Some(save) = save else {
                    return Vec::new();
                };
                let mut out = vec![Cmd::Ask(save), Cmd::Cue(cue::SELECT)];
                out.extend(self.edits_changed(now));
                out
            }
            Tool::Razor => self.edit(now, cue::SELECT, |l, g| l.razor(t, g)),
            Tool::Snap => match self.editor.as_mut() {
                Some(e) => {
                    e.snapping = !e.snapping;
                    vec![Cmd::Cue(cue::SELECT)]
                }
                None => Vec::new(),
            },
            Tool::Marker => {
                let Some(e) = self.editor.as_ref() else {
                    return Vec::new();
                };
                let Feed::Piece { source, .. } = e.feed(Duration::from_micros(t)) else {
                    return Vec::new();
                };
                self.edit(now, cue::MARKER, |l, g| l.toggle_marker(us(source), g))
            }
            Tool::In => {
                let piece = self.editor.as_ref().and_then(|e| e.piece_at(t));
                let mut out = self.edit(now, cue::SELECT, |l, g| l.trim_in(t, g));
                // The frame under the playhead now starts its piece: the playhead
                // stays on it.
                if !out.is_empty()
                    && let Some((i, true)) = piece
                    && let Some(span) = self
                        .editor
                        .as_ref()
                        .and_then(|e| e.edits().spans().get(i).copied())
                {
                    out.push(self.playhead_to(span.start, now));
                }
                out
            }
            Tool::Out => self.edit(now, cue::SELECT, |l, g| l.trim_out(t, g)),
            Tool::Title => self.new_title(t),
            Tool::Scale => match &self.editor {
                Some(e) if e.filled().is_some() => self.stretch(None, now),
                Some(e) if e.scales() => self.stretch(Some(Fill::WIDE), now),
                _ => Vec::new(),
            },
            Tool::Lift | Tool::Ripple => {
                let Some((i, piece)) = self.editor.as_ref().and_then(|e| e.acted_on(t)) else {
                    return Vec::new();
                };
                if let Some(e) = self.editor.as_mut() {
                    e.selected = None;
                }
                let ripple = tool == Tool::Ripple;
                let mut out = self.edit(now, cue::DELETE, |l, _| match (piece, ripple) {
                    (false, _) => l.close_gap(i),
                    (true, false) => l.lift(i),
                    (true, true) => l.ripple(i),
                });
                // What followed moved up into the playhead's piece: start it there.
                if !out.is_empty()
                    && (ripple || !piece)
                    && let Some(span) = self
                        .editor
                        .as_ref()
                        .and_then(|e| e.edits().spans().get(i).copied())
                {
                    out.push(self.playhead_to(span.start, now));
                }
                out
            }
        }
    }

    /// Keys the editor answers in the player; `None` for the player's own.
    pub(super) fn editor_key(&mut self, key: Key, mods: Mods, now: Timestamp) -> Option<Vec<Cmd>> {
        self.editor.as_ref()?;
        let tool = match (key, mods.ctrl, mods.shift) {
            (Key::Letter('Z'), true, false) => Tool::Undo,
            (Key::Letter('Z'), true, true) | (Key::Letter('Y'), true, _) => Tool::Redo,
            (Key::Letter('D'), true, _) => return Some(self.dissolve_nearest(now)),
            (Key::Letter('T'), true, _) => Tool::Title,
            (_, true, _) => return None,
            // A selected title: Enter types its words, Delete takes it,
            // Alt+Up and Alt+Down step its size, Escape lets go of it.
            (Key::Enter, ..) if self.editor.as_ref()?.title_selection().is_some() => {
                let i = self.editor.as_ref()?.title_selection()?;
                self.type_title(i);
                return Some(Vec::new());
            }
            (Key::Delete | Key::Backspace, ..)
                if self.editor.as_ref()?.title_selection().is_some() =>
            {
                return Some(self.remove_title(now));
            }
            (Key::Up | Key::Down, _, _)
                if mods.alt && self.editor.as_ref()?.title_selection().is_some() =>
            {
                return Some(self.title_size(key == Key::Up, now));
            }
            (Key::Escape, ..) if self.editor.as_ref()?.title_selection().is_some() => {
                self.editor.as_mut()?.title = None;
                return Some(Vec::new());
            }
            (Key::Letter('I'), ..) => Tool::In,
            (Key::Letter('O'), ..) => Tool::Out,
            (Key::Letter('C'), ..) => Tool::Razor,
            (Key::Letter('S'), ..) => Tool::Snap,
            (Key::Letter('M'), ..) => Tool::Marker,
            (Key::Letter('W'), ..) => Tool::Scale,
            (Key::Delete, _, true) => Tool::Ripple,
            (Key::Delete, _, false) => Tool::Lift,
            // Alt+arrows carry the selected piece (or the one playing) a place
            // earlier or later.
            (Key::Left | Key::Right, _, _) if mods.alt => {
                let t = self.playhead(now)?;
                let (i, _) = self
                    .editor
                    .as_ref()
                    .and_then(|e| e.acted_on(t))
                    .filter(|(_, piece)| *piece)?;
                let n = self.editor.as_ref()?.edits().pieces.len();
                let to = if key == Key::Left {
                    i.checked_sub(1)
                } else {
                    Some(i + 1).filter(|j| *j < n)
                };
                return Some(match to {
                    Some(j) => self.move_piece(i, j, now),
                    None => vec![Cmd::Cue(cue::FAILED)],
                });
            }
            // Alt+Up and Alt+Down: the selected piece (or the one playing) a
            // step faster or slower.
            (Key::Up | Key::Down, _, _) if mods.alt => {
                return Some(self.piece_speed(Some(key == Key::Up), now));
            }
            // Escape closes the transition menu, then lets go of the selection.
            (Key::Escape, ..) if self.editor.as_ref()?.knob.is_some() => {
                self.editor.as_mut()?.knob = None;
                return Some(Vec::new());
            }
            (Key::Escape, ..) => {
                let e = self.editor.as_mut()?;
                e.selection()?;
                e.selected = None;
                return Some(Vec::new());
            }
            _ => return None,
        };
        Some(self.tool(tool, now))
    }

    // ---- titles ------------------------------------------------------------------

    /// A new title at timeline `t`, its words typed now: it is made when they are
    /// kept. Past the end there is nothing to put it over.
    fn new_title(&mut self, t: u64) -> Vec<Cmd> {
        let Some(e) = self.editor.as_mut() else {
            return Vec::new();
        };
        let end = e.edits().duration();
        if t >= end {
            return vec![Cmd::Cue(cue::FAILED)];
        }
        e.selected = None;
        e.title = None;
        e.drafting = Some(TitleDraft {
            index: None,
            title: Title {
                from_us: t,
                to_us: (t + TITLE_US).min(end),
                ..Title::default()
            },
            fresh: false,
        });
        vec![Cmd::Cue(cue::SELECT)]
    }

    /// Title `i`'s words are typed: the first key replaces them.
    fn type_title(&mut self, i: usize) {
        let Some(e) = self.editor.as_mut() else {
            return;
        };
        let Some(title) = e.edits().titles.get(i).cloned() else {
            return;
        };
        e.drafting = Some(TitleDraft {
            index: Some(i),
            title,
            fresh: true,
        });
    }

    /// Text typed into a title's words, if they are being typed.
    pub(super) fn title_typed(&mut self, text: &str) -> bool {
        let Some(d) = self.editor.as_mut().and_then(|e| e.drafting.as_mut()) else {
            return false;
        };
        let printable: String = text.chars().filter(|c| !c.is_control()).collect();
        if printable.is_empty() {
            return true;
        }
        if d.fresh {
            d.title.words.clear();
            d.fresh = false;
        }
        d.title.words.push_str(&printable);
        true
    }

    /// The keys that edit a title's words being typed: Backspace, Shift+Enter for
    /// a new line, Enter to keep them, Escape to drop them. Every other key waits,
    /// so nothing under the words moves, but Ctrl's shortcuts.
    pub(super) fn title_key(&mut self, key: Key, mods: Mods, now: Timestamp) -> Option<Vec<Cmd>> {
        let d = self.editor.as_mut()?.drafting.as_mut()?;
        match key {
            Key::Backspace => {
                if d.fresh {
                    d.title.words.clear();
                } else {
                    d.title.words.pop();
                }
                d.fresh = false;
                Some(Vec::new())
            }
            Key::Enter if mods.shift => {
                if d.fresh {
                    d.title.words.clear();
                }
                d.title.words.push('\n');
                d.fresh = false;
                Some(Vec::new())
            }
            Key::Enter => Some(self.commit_title(now)),
            Key::Escape => {
                self.editor.as_mut()?.drafting = None;
                Some(Vec::new())
            }
            _ if mods.ctrl => None,
            _ => Some(Vec::new()),
        }
    }

    /// Keeps the typed words, as one step, and selects their title. A new title
    /// with no words is not made; an old one typed away to nothing keeps its own.
    pub(super) fn commit_title(&mut self, now: Timestamp) -> Vec<Cmd> {
        let Some(draft) = self.editor.as_mut().and_then(|e| e.drafting.take()) else {
            return Vec::new();
        };
        if draft.title.words.trim().is_empty() {
            return Vec::new();
        }
        let mut landed = draft.index;
        let out = self.edit(now, cue::CONFIRM, |l, _| {
            if let Some(i) = draft.index {
                let Some(mut title) = l.titles.get(i).cloned() else {
                    return false;
                };
                title.words = draft.title.words.clone();
                l.set_title(i, title).is_some()
            } else {
                let Some(i) = l.add_title(draft.title.from_us) else {
                    return false;
                };
                landed = Some(l.set_title(i, draft.title.clone()).unwrap_or(i));
                true
            }
        });
        if let Some(e) = self.editor.as_mut() {
            e.title = landed;
            e.selected = None;
        }
        out
    }

    /// Takes the selected title out.
    fn remove_title(&mut self, now: Timestamp) -> Vec<Cmd> {
        let Some(i) = self.editor.as_ref().and_then(|e| e.title_selection()) else {
            return Vec::new();
        };
        if let Some(e) = self.editor.as_mut() {
            e.title = None;
        }
        self.edit(now, cue::DELETE, |l, _| l.remove_title(i))
    }

    /// The selected title's words (or the new one's) a size bigger or smaller; at
    /// either end of the sizes, the failed cue.
    fn title_size(&mut self, bigger: bool, now: Timestamp) -> Vec<Cmd> {
        let Some(e) = self.editor.as_mut() else {
            return Vec::new();
        };
        if let Some(d) = e.drafting.as_mut().filter(|d| d.index.is_none()) {
            let size = d.title.step_size(bigger);
            if size == d.title.size {
                return vec![Cmd::Cue(cue::FAILED)];
            }
            d.title.size = size;
            return vec![Cmd::Cue(cue::SELECT)];
        }
        let Some(i) = e
            .drafting
            .as_ref()
            .and_then(|d| d.index)
            .or(e.title_selection())
        else {
            return Vec::new();
        };
        let Some(title) = e.edits().titles.get(i).cloned() else {
            return Vec::new();
        };
        let size = title.step_size(bigger);
        if size == title.size {
            return vec![Cmd::Cue(cue::FAILED)];
        }
        self.edit(now, cue::SELECT, |l, _| {
            let mut title = l.titles[i].clone();
            title.size = size;
            l.set_title(i, title).is_some()
        })
    }

    /// A press on title `i`'s stretch: it is selected, and near an end that end
    /// moves, elsewhere all of it is carried.
    fn title_bar_press(&mut self, i: usize, layout: &Layout, tokens: &Tokens) -> Vec<Cmd> {
        let Some(film) = layout.clips.player.as_ref().map(|p| p.film) else {
            return Vec::new();
        };
        let x = self.pointer.0;
        let Some(e) = self.editor.as_mut() else {
            return Vec::new();
        };
        let Some(title) = e.edits().titles.get(i).cloned() else {
            return Vec::new();
        };
        let fresh = e.title_selection() != Some(i);
        e.title = Some(i);
        e.selected = None;
        let reach = tokens.layout.handle;
        let (x0, x1) = (e.x_of(title.from_us, film), e.x_of(title.to_us, film));
        // The nearer end, where both are in reach of a short one.
        let edge = match ((x - x0).abs() <= reach, (x - x1).abs() <= reach) {
            (true, true) => Some((x - x0).abs() > (x - x1).abs()),
            (true, false) => Some(false),
            (false, true) => Some(true),
            (false, false) => None,
        };
        e.begin(Drag::Title {
            title: i,
            edge,
            press_us: e.t_of(x, film),
            was: (title.from_us, title.to_us),
        });
        if fresh {
            vec![Cmd::Cue(cue::SELECT)]
        } else {
            Vec::new()
        }
    }

    /// The pointer moved, carrying a title along the timeline or moving an end:
    /// on the frame grid, snapping to edges, markers and the playhead, at least a
    /// frame long and inside the timeline.
    fn drag_title(&mut self, x: f64, now: Timestamp, layout: &Layout, tokens: &Tokens) {
        let Some(film) = layout.clips.player.as_ref().map(|p| p.film) else {
            return;
        };
        let playhead = self.playhead(now).unwrap_or(0);
        let Some(e) = self.editor.as_mut() else {
            return;
        };
        let Some((
            Drag::Title {
                title,
                edge,
                press_us,
                was,
            },
            _,
        )) = e.drag
        else {
            return;
        };
        let (_, span) = e.window();
        let reach = (tokens.layout.snap / film.w.max(1.0) * span as f64) as u64;
        let t = e.t_of(x, film);
        let end = e.edits().duration();
        let frame = e.grid.frame_us().max(1);
        let (from, to) = match edge {
            Some(false) => {
                let at = e.snapped_title(t, reach, playhead);
                (at.min(was.1.saturating_sub(frame)), was.1)
            }
            Some(true) => {
                let at = e.snapped_title(t, reach, playhead);
                (was.0, at.max(was.0 + frame))
            }
            None => {
                let len = was.1 - was.0;
                let moved = was.0 as i64 + t as i64 - press_us as i64;
                let start = moved.clamp(0, end.saturating_sub(len) as i64) as u64;
                let at = e.snapped_title(start, reach, playhead);
                (at, at + len)
            }
        };
        let mut landed = None;
        e.drag_to(|l| {
            let Some(mut moved) = l.titles.get(title).cloned() else {
                return false;
            };
            (moved.from_us, moved.to_us) = (from, to);
            landed = l.set_title(title, moved);
            landed.is_some()
        });
        // Carried past another's start, its place among the titles changes.
        if let Some(j) = landed {
            e.title = Some(j);
            if let Some((Drag::Title { title, .. }, _)) = &mut e.drag {
                *title = j;
            }
        }
    }

    /// A press on title `i`'s words on the picture: it is selected and can be
    /// moved about.
    fn title_box_press(&mut self, i: usize, layout: &Layout) -> Vec<Cmd> {
        let Some(from) = Self::on_frame(layout, self.pointer) else {
            return Vec::new();
        };
        let Some(e) = self.editor.as_mut() else {
            return Vec::new();
        };
        let Some(title) = e.edits().titles.get(i).cloned() else {
            return Vec::new();
        };
        let selected = e.title_selection() == Some(i);
        e.title = Some(i);
        e.selected = None;
        e.begin(Drag::Place {
            title: i,
            from,
            was: (title.x, title.y),
            selected,
            carried: false,
        });
        if selected {
            Vec::new()
        } else {
            vec![Cmd::Cue(cue::SELECT)]
        }
    }

    /// The pointer moved, moving a title about the picture: its middle snaps to
    /// the frame's middle within reach.
    fn place_title(&mut self, layout: &Layout, tokens: &Tokens) {
        let Some(frame) = layout
            .clips
            .player
            .as_ref()
            .map(|p| p.crop.unwrap_or(p.picture))
        else {
            return;
        };
        let Some(at) = Self::on_frame(layout, self.pointer) else {
            return;
        };
        let Some(e) = self.editor.as_mut() else {
            return;
        };
        let Some((
            Drag::Place {
                title,
                from,
                was,
                carried,
                ..
            },
            _,
        )) = &mut e.drag
        else {
            return;
        };
        let (title, from, was) = (*title, *from, *was);
        let moved = ((at.0 - from.0) * frame.w).hypot((at.1 - from.1) * frame.h);
        *carried = *carried || moved > tokens.layout.handle;
        if !*carried {
            return;
        }
        let near = |v: f64, size: f64| {
            if ((v - 0.5) * size).abs() <= tokens.layout.snap {
                0.5
            } else {
                v.clamp(0.0, 1.0)
            }
        };
        let x = near(was.0 + at.0 - from.0, frame.w);
        let y = near(was.1 + at.1 - from.1, frame.h);
        e.drag_to(|l| {
            let Some(mut placed) = l.titles.get(title).cloned() else {
                return false;
            };
            (placed.x, placed.y) = (x, y);
            l.set_title(title, placed).is_some()
        });
    }

    /// Where `pointer` is on the frame the export makes (the crop, else the
    /// picture), as fractions of it.
    fn on_frame(layout: &Layout, pointer: (f64, f64)) -> Option<(f64, f64)> {
        let player = layout.clips.player.as_ref()?;
        let frame = player.crop.unwrap_or(player.picture);
        Some((
            (pointer.0 - frame.x) / frame.w.max(1.0),
            (pointer.1 - frame.y) / frame.h.max(1.0),
        ))
    }

    /// The drag on a piece under way, if any.
    fn piece_drag(&self) -> Option<Drag> {
        match self.editor.as_ref()?.drag {
            Some((d @ (Drag::Head { .. } | Drag::Tail { .. } | Drag::Move { .. }), _)) => Some(d),
            _ => None,
        }
    }

    /// A press on the filmstrip, on the selected piece: near an edge it trims,
    /// elsewhere on it it is carried. `None` anywhere else: the press
    /// scrubs; so does one while the edits cannot change.
    fn film_press(&mut self, layout: &Layout, tokens: &Tokens) -> Option<Vec<Cmd>> {
        let film = layout.clips.player.as_ref()?.film;
        let (x, y) = self.pointer;
        if y < film.y || y >= film.y + film.h {
            return None;
        }
        let e = self.editor.as_mut().filter(|e| e.editable())?;
        let i = e.selection()?;
        let span = *e.edits().spans().get(i)?;
        let reach = tokens.layout.handle;
        let t = e.t_of(x, film);
        let drag = if (x - e.x_of(span.start, film)).abs() <= reach {
            edge_drag(e, i, false)?
        } else if (x - e.x_of(span.end, film)).abs() <= reach {
            edge_drag(e, i, true)?
        } else if (span.start..span.end).contains(&t) {
            Drag::Move {
                piece: i,
                press_x: x,
                press_us: t,
                at_us: t,
                carried: false,
            }
        } else {
            return None;
        };
        e.begin(drag);
        Some(Vec::new())
    }

    /// A press on the timeline at `t` selects the piece there when it is on the
    /// filmstrip, and lets go of the selection anywhere else. True when the
    /// selection changed to a piece.
    fn select_piece(&mut self, t: u64, layout: &Layout) -> bool {
        let Some(film) = layout.clips.player.as_ref().map(|p| p.film) else {
            return false;
        };
        let y = self.pointer.1;
        let Some(e) = self.editor.as_mut() else {
            return false;
        };
        let on_film = y >= film.y && y < film.y + film.h;
        let piece = match e.edits().at(t) {
            glint_core::edits::Spot::Piece { index, .. } if on_film => Some(index),
            _ => None,
        };
        let changed = piece.is_some() && piece != e.selection();
        e.selected = piece;
        changed
    }

    /// The pointer moved, dragging a piece's edge or carrying it.
    fn drag_piece(&mut self, x: f64, now: Timestamp, layout: &Layout, tokens: &Tokens) -> Vec<Cmd> {
        let Some(film) = layout.clips.player.as_ref().map(|p| p.film) else {
            return Vec::new();
        };
        let playhead = self.playhead(now).unwrap_or(0);
        let Some(e) = self.editor.as_mut() else {
            return Vec::new();
        };
        let Some((drag, stepped)) = e.drag else {
            return Vec::new();
        };
        let (_, span) = e.window();
        let reach = (tokens.layout.snap / film.w.max(1.0) * span as f64) as u64;
        let t = e.t_of(x, film);
        let grid = e.grid;
        let source = e.source_us;
        // The edge moved by timeline `t - at`: as much source as that plays at
        // the piece's speed.
        let pieces = e.edits().pieces.clone();
        let shift = |i: usize, was: u64, (t, at): (u64, u64)| {
            let p = pieces.get(i).copied().unwrap_or_default();
            if t >= at {
                was + p.source_len(t - at)
            } else {
                was.saturating_sub(p.source_len(at - t))
            }
        };
        match drag {
            Drag::Head {
                piece,
                from_us,
                start_us,
            } => {
                let t = e.snapped_edge(t, reach, piece, playhead);
                e.drag_to(|l| l.trim_head(piece, shift(piece, from_us, (t, start_us)), grid));
            }
            Drag::Tail {
                piece,
                to_us,
                end_us,
            } => {
                let t = e.snapped_edge(t, reach, piece, playhead);
                e.drag_to(|l| l.trim_tail(piece, shift(piece, to_us, (t, end_us)), source, grid));
            }
            Drag::Move {
                piece,
                press_x,
                press_us,
                carried,
                ..
            } => {
                let carried = carried || (x - press_x).abs() > tokens.layout.handle;
                e.drag = Some((
                    Drag::Move {
                        piece,
                        press_x,
                        press_us,
                        at_us: t,
                        carried,
                    },
                    stepped,
                ));
                return Vec::new();
            }
            _ => return Vec::new(),
        }
        self.edits_changed(now)
    }

    /// An arrow on the selected piece's trim handle (its tail's, or its head's): the
    /// edge a frame `later` or earlier on the timeline, as a drag of it would leave
    /// it, one undo step, saved. A step it cannot take, the failed cue.
    pub(super) fn nudge_trim(&mut self, tail: bool, later: bool, now: Timestamp) -> Vec<Cmd> {
        let Some(e) = self.editor.as_ref() else {
            return Vec::new();
        };
        let Some(i) = e.selection() else {
            return Vec::new();
        };
        let Some(p) = e.edits().pieces.get(i).copied() else {
            return Vec::new();
        };
        let (by, source) = (p.source_len(e.grid.frame_us()), e.source_us);
        let step = |at: u64| {
            if later {
                at + by
            } else {
                at.saturating_sub(by)
            }
        };
        let out = if tail {
            self.edit(now, cue::SELECT, |l, g| {
                l.trim_tail(i, step(p.to_us), source, g)
            })
        } else {
            self.edit(now, cue::SELECT, |l, g| l.trim_head(i, step(p.from_us), g))
        };
        if out.is_empty() {
            vec![Cmd::Cue(cue::FAILED)]
        } else {
            out
        }
    }

    /// Piece `i` moves to place `j`: one undo step, the select cue, and it stays
    /// selected where it landed.
    /// The selected piece (or the one playing) a step faster or slower, or back to
    /// recorded speed (`None`). What follows moves with its end; the moment
    /// under the playhead stays under it. At either end of the speeds, the failed
    /// cue.
    fn piece_speed(&mut self, faster: Option<bool>, now: Timestamp) -> Vec<Cmd> {
        let Some(t) = self.playhead(now) else {
            return Vec::new();
        };
        let Some(e) = self.editor.as_ref() else {
            return Vec::new();
        };
        let Some((i, true)) = e.acted_on(t) else {
            return vec![Cmd::Cue(cue::FAILED)];
        };
        let was = e.edits().pieces[i].speed() as u16;
        let pct = faster.map_or(100, |f| glint_core::edits::step_speed(was, f));
        if pct == was {
            return if faster.is_some() {
                vec![Cmd::Cue(cue::FAILED)]
            } else {
                Vec::new()
            };
        }
        let held = match e.edits().at(t) {
            glint_core::edits::Spot::Piece { index, source_us } if index == i => Some(source_us),
            _ => None,
        };
        let mut out = self.edit(now, cue::SELECT, |l, _| l.set_speed(i, pct));
        let to = held.and_then(|source| {
            let edits = self.editor.as_ref()?.edits();
            let (span, p) = (edits.spans().get(i).copied()?, edits.pieces.get(i)?);
            Some(span.start + p.timeline_len(source.saturating_sub(p.from_us)))
        });
        if let Some(to) = to {
            out.push(self.playhead_to(to, now));
        }
        out
    }

    /// A knob pressed: its transition's menu opens, or closes.
    fn toggle_knob(&mut self, knob: crate::editor::Knob) -> Vec<Cmd> {
        let Some(e) = self.editor.as_mut() else {
            return Vec::new();
        };
        e.knob = if e.knob == Some(knob) {
            None
        } else {
            Some(knob)
        };
        vec![Cmd::Cue(cue::SELECT)]
    }

    /// The open menu's knob takes `blend`, and the menu closes.
    fn set_blend(&mut self, blend: Blend, now: Timestamp) -> Vec<Cmd> {
        let Some(knob) = self.editor.as_mut().and_then(|e| e.knob.take()) else {
            return Vec::new();
        };
        self.set_transition(knob, now, |t| Transition { blend, ..t })
    }

    /// The open menu's transition a step longer or shorter; at either end, the
    /// failed cue. The menu stays open.
    fn step_transition(&mut self, longer: bool, now: Timestamp) -> Vec<Cmd> {
        let Some(knob) = self.editor.as_ref().and_then(|e| e.knob) else {
            return Vec::new();
        };
        let was = self.editor.as_ref().and_then(|e| e.transition(knob));
        let Some(was) = was else {
            return Vec::new();
        };
        let us = glint_core::edits::step_length(was.us, longer);
        if us == was.us {
            return vec![Cmd::Cue(cue::FAILED)];
        }
        // A length is chosen to be seen: a cut becomes the menu's first blend.
        let blend = match was.blend {
            Blend::Cut if knob.out || !self.joined(knob.piece) => Blend::Dip,
            Blend::Cut => Blend::Dissolve,
            b => b,
        };
        self.set_transition(knob, now, |_| Transition { blend, us })
    }

    fn joined(&self, i: usize) -> bool {
        self.editor.as_ref().is_some_and(|e| e.edits().joined(i))
    }

    fn set_transition(
        &mut self,
        knob: crate::editor::Knob,
        now: Timestamp,
        to: impl FnOnce(Transition) -> Transition,
    ) -> Vec<Cmd> {
        let Some(was) = self.editor.as_ref().and_then(|e| e.transition(knob)) else {
            return Vec::new();
        };
        let next = to(was);
        let out = self.edit(now, cue::SELECT, |l, _| {
            if knob.out {
                l.set_out(knob.piece, next)
            } else {
                l.set_into(knob.piece, next)
            }
        });
        if out.is_empty() {
            vec![Cmd::Cue(cue::SELECT)]
        } else {
            out
        }
    }

    /// Ctrl+D (Premiere's): a dissolve on the cut between two pieces nearest the
    /// playhead, or a cut again if it has one. Without such a cut, the
    /// failed cue.
    fn dissolve_nearest(&mut self, now: Timestamp) -> Vec<Cmd> {
        let Some(t) = self.playhead(now) else {
            return Vec::new();
        };
        let nearest = self.editor.as_ref().and_then(|e| {
            e.knobs()
                .into_iter()
                .filter(|k| k.between)
                .min_by_key(|k| k.at_us.abs_diff(t))
                .map(|k| k.knob)
        });
        let Some(knob) = nearest else {
            return vec![Cmd::Cue(cue::FAILED)];
        };
        self.set_transition(knob, now, |t| Transition {
            blend: if t.blend == Blend::Dissolve {
                Blend::Cut
            } else {
                Blend::Dissolve
            },
            ..t
        })
    }

    fn move_piece(&mut self, i: usize, j: usize, now: Timestamp) -> Vec<Cmd> {
        let out = self.edit(now, cue::SELECT, |l, _| l.move_piece(i, j));
        if !out.is_empty()
            && let Some(e) = self.editor.as_mut()
        {
            e.selected = Some(j);
        }
        out
    }

    /// The render button (and Ctrl+E): renders the edits to where they go, or
    /// stops the render running, wherever it was going. Before the clip's saved edits
    /// are read, the failed cue: the file would be without them.
    pub(super) fn render(&mut self) -> Vec<Cmd> {
        if self.editor.as_ref().is_some_and(|e| !e.loaded) {
            return vec![Cmd::Cue(cue::FAILED)];
        }
        let running = self
            .editor
            .as_ref()
            .and_then(|e| e.export.filter(|_| e.exporting()));
        let to = running.map_or(self.destination(), |x| x.preset);
        if running.is_none()
            && let (Some(e), Some(p)) = (self.editor.as_ref(), self.asked(to))
            && e.refused(&p, &self.presets.ladder)
        {
            return vec![Cmd::Cue(cue::FAILED)];
        }
        self.render_or_cancel(to)
    }

    /// The preset a render to destination `to` (`None` a file) asks the service
    /// for: on the export page, as the page makes it; else the preset's
    /// own. `None`: the export as edited, in the clip's own format.
    pub fn asked(&self, to: Option<usize>) -> Option<Preset> {
        let base = to.and_then(|i| self.presets.presets.get(i));
        if self.editor.as_ref().is_some_and(|e| e.page) {
            self.output.preset(base)
        } else {
            base.cloned()
        }
    }

    /// The formats the chosen destination can be made in on the export page:
    /// for a file, the clip's own first; then each codec this machine
    /// encodes, H.264 first. An export opens whichever encoder makes the one
    /// chosen.
    pub fn formats(&self) -> Vec<Option<Codec>> {
        let offered: Vec<Codec> = self
            .status
            .iter()
            .flat_map(|s| s.encoders.iter())
            .flat_map(|o| o.codecs.iter().copied())
            .collect();
        let codecs = [Codec::H264, Codec::Hevc, Codec::Av1]
            .into_iter()
            .filter(|c| *c == Codec::H264 || offered.contains(c));
        let file = self.destination().is_none().then_some(None);
        file.into_iter().chain(codecs.map(Some)).collect()
    }

    /// The picture sizes the export page offers: the shorter side, px;
    /// 0 the edits' own, then each smaller one.
    pub fn out_sizes(&self) -> Vec<u32> {
        self.editor
            .as_ref()
            .and_then(|e| e.makes(None, &self.presets.ladder))
            .map_or_else(|| vec![0], |(w, h, _)| Output::sizes((w, h)))
    }

    /// The frame rates the export page offers: 0 the clip's own, then each lower.
    pub fn out_rates(&self) -> Vec<u32> {
        self.editor
            .as_ref()
            .map_or_else(|| vec![0], |e| Output::rates(e.grid.fps()))
    }

    /// Whether the chosen destination holds a render to a size cap: the ladder,
    /// not the quality, sets its bitrate.
    pub fn capped(&self) -> bool {
        self.destination()
            .and_then(|i| self.presets.presets.get(i))
            .is_some_and(|p| p.size_mb > 0.0)
    }

    /// How many of the settings of how the picture is encoded matter for what is
    /// chosen: none for a copy in the clip's own format, and not the last where a
    /// place's one cap decides it.
    pub fn outs_shown(&self) -> usize {
        use crate::clips_view::{OUTS, offered_caps};
        match self.output.codec {
            None => 0,
            Some(_) if self.capped() && offered_caps(self).is_empty() => OUTS - 1,
            Some(_) => OUTS,
        }
    }

    /// The export page's format chosen: the clip's own keeps its size
    /// and rate; another starts from them. While a render runs nothing changes;
    /// one the machine cannot make plays the failed cue.
    pub(super) fn out_format(&mut self, codec: Option<Codec>) -> Vec<Cmd> {
        if self.editor.as_ref().is_none_or(Editor::exporting) || self.output.codec == codec {
            return Vec::new();
        }
        if !self.formats().contains(&codec) {
            return vec![Cmd::Cue(cue::FAILED)];
        }
        self.output.codec = codec;
        if codec.is_none() {
            self.output.max_size = 0;
            self.output.max_fps = 0;
        }
        vec![Cmd::Cue(cue::SELECT)]
    }

    /// The export page's picture size (`size`) or frame rate (`rate`) chosen: only
    /// in another format, the clip's own copies its pictures as they are.
    pub(super) fn out_step(&mut self, size: Option<u32>, rate: Option<u32>) -> Vec<Cmd> {
        if self.editor.as_ref().is_none_or(Editor::exporting) {
            return Vec::new();
        }
        if self.output.codec.is_none() {
            return vec![Cmd::Cue(cue::FAILED)];
        }
        let before = self.output;
        if let Some(size) = size.filter(|s| self.out_sizes().contains(s)) {
            self.output.max_size = size;
        }
        if let Some(rate) = rate.filter(|r| self.out_rates().contains(r)) {
            self.output.max_fps = rate;
        }
        if self.output == before {
            Vec::new()
        } else {
            vec![Cmd::Cue(cue::SELECT)]
        }
    }

    /// The export page's quality at `place` along its slider: it follows the hand
    /// (and the keys) without a cue.
    pub(super) fn out_quality(&mut self, place: f32) -> Vec<Cmd> {
        if self.output.codec.is_some()
            && !self.capped()
            && self.editor.as_ref().is_some_and(|e| !e.exporting())
        {
            self.output.bitrate_kbps = Output::kbps_at(f64::from(place));
        }
        Vec::new()
    }

    /// Where a render goes: a preset that still exists, else the export.
    pub fn destination(&self) -> Option<usize> {
        self.render_to.filter(|i| *i < self.presets.presets.len())
    }

    /// Whether the `n`th destination (0 the export, `n + 1` a preset) can be
    /// chosen for the edits as they stand: a preset may be too short or too small
    /// for them, at its cap and at every cap it offers.
    pub fn destination_open(&self, n: usize) -> bool {
        let Some(i) = n.checked_sub(1) else {
            return true;
        };
        match (self.editor.as_ref(), self.presets.presets.get(i)) {
            // A place that offers caps can be chosen when any of them takes the
            // edits, so a larger cap is never hidden behind a small one.
            (Some(e), Some(p)) => {
                !e.refused(p, &self.presets.ladder)
                    || (0..p.caps.len()).any(|c| self.cap_fits(i, c))
            }
            _ => false,
        }
    }

    /// Whether destination `n` takes the edits as it is set now, its cap
    /// included: what its render needs.
    pub fn destination_fits(&self, n: usize) -> bool {
        let Some(i) = n.checked_sub(1) else {
            return true;
        };
        match (self.editor.as_ref(), self.presets.presets.get(i)) {
            (Some(e), Some(p)) => !e.refused(p, &self.presets.ladder),
            _ => false,
        }
    }

    /// Whether the `i`th preset's `c`th cap takes the edits.
    pub fn cap_fits(&self, i: usize, c: usize) -> bool {
        let (Some(e), Some(p)) = (self.editor.as_ref(), self.presets.presets.get(i)) else {
            return false;
        };
        let Some(cap) = p.caps.get(c) else {
            return false;
        };
        let capped = glint_core::presets::Preset {
            size_mb: *cap,
            ..p.clone()
        };
        !e.refused(&capped, &self.presets.ladder)
    }

    /// What an export to the chosen destination makes of the edits as they stand:
    /// width, height and frames per second, and the cap it is held to,
    /// MB (0 for none). `None` when it cannot take them.
    pub fn destination_makes(&self) -> Option<((u32, u32, u32), f64)> {
        let e = self.editor.as_ref()?;
        let preset = self.asked(self.destination());
        let made = e.makes(preset.as_ref(), &self.presets.ladder)?;
        Some((made, preset.map_or(0.0, |p| p.size_mb)))
    }

    /// The shape the chosen destination holds the picture to (a short is
    /// upright), when it has one of its own.
    pub fn locked_shape(&self) -> Option<Aspect> {
        self.destination()
            .and_then(|i| self.presets.presets.get(i))
            .and_then(|p| p.shape.aspect())
    }

    /// The share panel opens out of its button, or closes into it, on
    /// its spring, faster from the keyboard; the export page comes in over the
    /// editor, or goes, on its own. Each from wherever it is, one at a
    /// time: opening one closes the other. The panel opens on a preset, the page on
    /// the chosen place's own settings. From the keyboard, the keyboard goes in to
    /// the chosen destination, and back to the button when it closes. Opening plays
    /// the select cue.
    pub(super) fn export_setup(
        &mut self,
        setup: Setup,
        open: bool,
        keyboard: bool,
        now: Timestamp,
        tokens: &Tokens,
    ) -> Vec<Cmd> {
        let mut out = Vec::new();
        let other = match setup {
            Setup::Panel => Setup::Page,
            Setup::Page => Setup::Panel,
        };
        if open && self.editor.as_ref().is_some_and(|e| e.shows(other)) {
            out.extend(self.export_setup(other, false, false, now, tokens));
        }
        // The share panel offers the presets only: it opens on one.
        if open && setup == Setup::Panel && self.destination().is_none() {
            let first = (1..=self.presets.presets.len()).find(|n| self.destination_open(*n));
            if let Some(n) = first {
                out.extend(
                    self.pick_destination(n, now)
                        .into_iter()
                        .filter(|c| !matches!(c, Cmd::Cue(_))),
                );
            }
        }
        let chosen = self.destination().map_or(0, |i| i + 1);
        let own = Output::of(self.destination().and_then(|i| self.presets.presets.get(i)));
        let reduced = self.reduced;
        let m = &tokens.motion.export;
        let Some(e) = self.editor.as_mut() else {
            return out;
        };
        let (shown, motion, spring, button) = match setup {
            Setup::Panel => (
                &mut e.panel,
                &mut e.panel_motion,
                if keyboard {
                    m.panel_keyboard
                } else {
                    m.panel_spring
                },
                Target::ExportPanel,
            ),
            Setup::Page => (
                &mut e.page,
                &mut e.page_motion,
                m.page_spring,
                Target::ExportPage,
            ),
        };
        if *shown == open {
            return out;
        }
        *shown = open;
        motion.go(open, now, spring, tokens, reduced);
        // The crop is moved only while one shows it.
        if !open && matches!(e.drag, Some((Drag::Crop { .. }, _))) {
            e.drag = None;
        }
        if open && setup == Setup::Page {
            self.output = own;
        }
        self.focus = match (keyboard, open) {
            (true, true) => Some(Target::RenderTo(chosen)),
            (true, false) => Some(button),
            (false, _) => None,
        };
        if open {
            out.push(Cmd::Cue(cue::SELECT));
        }
        out
    }

    /// Sets the chosen place's size cap to its `i`th: at once here, and
    /// in `presets.toml`, so it stays the place's cap.
    pub(super) fn pick_cap(&mut self, i: usize) -> Vec<Cmd> {
        if self.editor.as_ref().is_none_or(|e| e.exporting()) {
            return Vec::new();
        }
        let Some(d) = self.destination() else {
            return Vec::new();
        };
        if !self.cap_fits(d, i) {
            return vec![Cmd::Cue(cue::FAILED)];
        }
        let Some(preset) = self.presets.presets.get_mut(d) else {
            return Vec::new();
        };
        let Some(cap) = preset.caps.get(i).copied() else {
            return Vec::new();
        };
        if preset.size_mb == cap {
            return Vec::new();
        }
        preset.size_mb = cap;
        let name = preset.name.clone();
        vec![
            Cmd::SetCap {
                preset: name,
                size_mb: cap,
            },
            Cmd::Cue(cue::SELECT),
        ]
    }

    /// The `n`th destination chosen (0 the export, `n + 1` a preset): renders go
    /// there. One that cannot take the edits at any cap it offers stays unchosen, with the failed cue;
    /// while a render runs nothing changes. A destination with a shape of its own
    /// frames the picture so, and the crop on it shows what it will make.
    pub(super) fn pick_destination(&mut self, n: usize, now: Timestamp) -> Vec<Cmd> {
        if n > self.presets.presets.len() || self.editor.as_ref().is_none_or(|e| e.exporting()) {
            return Vec::new();
        }
        if !self.destination_open(n) {
            return vec![Cmd::Cue(cue::FAILED)];
        }
        self.render_to = n.checked_sub(1);
        self.output = Output::of(self.destination().and_then(|i| self.presets.presets.get(i)));
        if let Some(aspect) = self.locked_shape()
            && self.editor.as_ref().and_then(|e| e.aspect()) != Some(aspect)
            && let Some(save) = self.editor.as_mut().and_then(|e| e.toggle_aspect(aspect))
        {
            let mut out = vec![Cmd::Ask(save), Cmd::Cue(cue::SELECT)];
            out.extend(self.edits_changed(now));
            return out;
        }
        vec![Cmd::Cue(cue::SELECT)]
    }

    /// Keys for the export panel: Ctrl+E opens it and renders (or
    /// stops the render running). While it is open, Escape closes it with the
    /// keyboard back on its button; Left and Right walk its controls as Tab does
    /// (it keeps the keyboard), Up and Down go a row up or down ([`arrow_step`]);
    /// Space presses the one the keyboard is on. `None` for the rest.
    pub(super) fn export_panel_key(
        &mut self,
        key: Key,
        mods: Mods,
        now: Timestamp,
        tokens: &Tokens,
        layout: &Layout,
    ) -> Option<Vec<Cmd>> {
        if self.tab != Tab::Clips || self.clips.showing().is_none() || self.clips.field.is_some() {
            return None;
        }
        let (panel, page) = self.editor.as_ref().map(|e| (e.panel, e.page))?;
        if key == Key::Letter('E') && mods.ctrl && !mods.alt {
            let mut out = self.export_setup(Setup::Page, true, true, now, tokens);
            out.extend(self.render());
            return Some(out);
        }
        // Alt moves a piece in the editor: on the page there is none to move.
        if !(panel || page) || mods.ctrl || (mods.alt && !page) {
            return None;
        }
        match key {
            Key::Escape if panel => Some(self.export_setup(Setup::Panel, false, true, now, tokens)),
            Key::Escape => Some(self.export_setup(Setup::Page, false, true, now, tokens)),
            // The quality slider takes Left and Right, a twentieth of its way.
            Key::Left | Key::Right if matches!(self.focus, Some(Target::OutQuality(_))) => {
                if !crate::able::can(self, Target::OutQuality(0.0)) {
                    return Some(vec![Cmd::Cue(cue::FAILED)]);
                }
                let step = if key == Key::Right { 0.05 } else { -0.05 };
                let place = Output::place_of(self.output.bitrate_kbps) + step;
                Some(self.out_quality(place.clamp(0.0, 1.0) as f32))
            }
            Key::Left | Key::Up | Key::Right | Key::Down => {
                // The arrows pass a disabled control by, as Tab does;
                // the one the keyboard is on stays a place to step from.
                let order: Vec<_> = layout
                    .order
                    .iter()
                    .filter(|(_, t)| {
                        self.focus.is_some_and(|f| t.same(f)) || crate::able::can(self, *t)
                    })
                    .copied()
                    .collect();
                let at = self
                    .focus
                    .and_then(|f| order.iter().position(|(_, t)| t.same(f)));
                if let Some(next) = arrow_step(&order, at, key) {
                    self.focus = Some(order[next].1);
                }
                Some(Vec::new())
            }
            Key::Space => {
                let focus = self.focus?;
                if !crate::able::can(self, focus) {
                    return Some(vec![Cmd::Cue(cue::FAILED)]);
                }
                Some(self.clips_target(focus, now, layout, tokens))
            }
            // The page shows no timeline: the editor's own keys wait,
            // so nothing out of sight is cut or goes. Tab and Enter move and
            // press; play, pause and the ends go on as in any player.
            Key::Tab
            | Key::Letter('K' | 'J' | 'L')
            | Key::Other(glint_core::hotkey::Key::Home | glint_core::hotkey::Key::End) => None,
            Key::Enter if self.focus.is_some() => None,
            _ if page && !panel => Some(Vec::new()),
            _ => None,
        }
    }

    /// A render to destination `preset` (`None` a file), as [`App::asked`] makes
    /// it: started, or stopped when it is the one running. While another runs,
    /// nothing happens.
    fn render_or_cancel(&mut self, preset: Option<usize>) -> Vec<Cmd> {
        let newest = self
            .status
            .as_ref()
            .and_then(|s| s.export.as_ref())
            .map(|x| x.job);
        let asked = self.asked(preset);
        let Some(e) = self.editor.as_mut() else {
            return Vec::new();
        };
        if e.exporting() {
            if e.export.is_some_and(|x| x.preset != preset) {
                return Vec::new();
            }
            e.export = None;
            return vec![
                Cmd::Ask(glint_core::ipc::Request::CancelExport),
                Cmd::Cue(cue::SELECT),
            ];
        }
        let request = match asked {
            Some(p) => e.share_request(newest, preset, &p, &self.presets.ladder),
            None => e.export_request(newest),
        };
        vec![Cmd::Ask(request), Cmd::Cue(cue::CONFIRM)]
    }

    /// The last render's file, if one finished while the clip was open.
    fn made_path(&self) -> Option<PathBuf> {
        let made = self.editor.as_ref()?.made.as_ref()?;
        self.clip_path(made)
    }

    /// The open clip's last render's trip to the webhook, if it was sent.
    pub fn sending(&self) -> Option<Sending> {
        let e = self.editor.as_ref()?;
        let made = e.made.as_ref()?;
        let trip = self
            .trips
            .iter()
            .find(|t| t.clip == e.id && t.made == *made);
        trip.map(|t| t.state)
    }

    /// Clip `id`'s render on its way to the webhook, as the clip opens: the newest.
    pub(super) fn on_its_way(&self, id: &str) -> Option<ClipId> {
        let on = |t: &&Trip| t.clip == id && t.state == Sending::Running;
        self.trips.iter().rfind(on).map(|t| t.made.clone())
    }

    /// Sends the last render to the webhook, unless it is on its way.
    fn send(&mut self) -> Vec<Cmd> {
        if !self.webhook || self.sending() == Some(Sending::Running) {
            return Vec::new();
        }
        let made = |e: &Editor| Some((e.id.clone(), e.made.clone()?));
        let Some((clip, made)) = self.editor.as_ref().and_then(made) else {
            return Vec::new();
        };
        let Some(path) = self.clip_path(&made) else {
            return Vec::new();
        };
        self.trips.retain(|t| t.state == Sending::Running);
        self.trips.push(Trip {
            clip: clip.clone(),
            made,
            path: path.clone(),
            state: Sending::Running,
        });
        vec![Cmd::Send { clip, path }, Cmd::Cue(cue::CONFIRM)]
    }

    /// The webhook took clip `clip`'s render at `path`, or not. It is heard wherever the
    /// user is by now; the render's own button shows it.
    pub(super) fn sent(&mut self, clip: &str, path: &Path, sent: bool, now: Timestamp) -> Vec<Cmd> {
        let its = |t: &Trip| t.state == Sending::Running && t.clip == clip && t.path == path;
        let Some(i) = self.trips.iter().position(its) else {
            return Vec::new();
        };
        self.trips[i].state = if sent {
            Sending::Sent(now)
        } else {
            Sending::Failed(now)
        };
        if sent && self.sending() == Some(Sending::Sent(now)) {
            self.glint.trigger(now, GlintKind::Full, self.reduced);
        }
        vec![Cmd::Cue(if sent { EXPORT_CUE } else { cue::FAILED })]
    }

    /// The editor goes with its clip. An export of it still running is kept.
    pub(super) fn drop_editor(&mut self) {
        let Some(e) = self.editor.take() else {
            return;
        };
        // One only asked for, while another runs, is about to be refused.
        if e.exporting()
            && let Some(x) = e.export
            && (x.job.is_some() || self.away.is_none())
        {
            self.away = Some((e.id, x));
        }
    }

    /// Clip `id`'s export still running, as it opens: the one asked for before it was
    /// closed, or one the status shows (asked for before this app started).
    pub(super) fn running_export(&mut self, id: &str) -> Option<Export> {
        if let Some((_, x)) = self.away.take_if(|(clip, _)| clip == id) {
            return Some(x);
        }
        let news = self.status.as_ref()?.export.as_ref()?;
        let presets = &self.presets.presets;
        let preset = presets.iter().position(|p| p.name == news.preset);
        Export::found(news, preset).filter(|_| news.clip == id)
    }

    /// The file at `path`, asked for or a finished share's own, went on the clipboard,
    /// or did not. What was asked for is said once it is done; a share's cue has
    /// sounded as it finished. Copy shows the check while the last render is what
    /// was copied last: not another clip's share that finished meanwhile.
    pub(super) fn copied(&mut self, paths: &[PathBuf], done: bool, now: Timestamp) -> Vec<Cmd> {
        let asked = std::mem::take(&mut self.copying);
        if !done {
            return vec![Cmd::Cue(cue::FAILED)];
        }
        let copied = self.made_path().is_some_and(|made| paths == [made]);
        if let Some(e) = self.editor.as_mut() {
            e.copied = copied;
        }
        if !asked {
            return Vec::new();
        }
        self.glint.trigger(now, GlintKind::Full, self.reduced);
        vec![Cmd::Cue(cue::CONFIRM)]
    }

    /// Edits among `cmds` go to the service, which may be away or wait for a disk:
    /// until it answers, they are newer than the file beside their clip.
    pub(super) fn edits_sent(&mut self, cmds: &[Cmd]) {
        for cmd in cmds {
            if let Cmd::Ask(Request::SaveEdits { id, edits }) = cmd {
                let before = self.saving.remove(id);
                let asked = before.as_ref().map_or(0, |s| s.asked) + 1;
                let edits = (**edits).clone();
                // The same once more waits longer; a change starts over.
                let same = before.filter(|s| s.edits == edits);
                let again = same.and_then(|s| s.again);
                let saving = Saving {
                    asked,
                    edits,
                    again,
                };
                self.saving.insert(id.clone(), saving);
            }
        }
    }

    /// Whether a render is still on its way to the webhook.
    pub fn sends_waiting(&self) -> bool {
        self.trips.iter().any(|t| t.state == Sending::Running)
    }

    /// Whether edits wait to be written beside their clips.
    pub fn edits_waiting(&self) -> bool {
        !self.saving.is_empty()
    }

    /// The edits that could not be written and are due again at `now`.
    pub(super) fn edits_due(&self, now: Timestamp) -> Vec<Cmd> {
        let due = |s: &Saving| s.asked == 0 && s.again.is_none_or(|(at, _)| now >= at);
        let due = self.saving.iter().filter(|(_, s)| due(s));
        due.map(|(id, s)| {
            Cmd::Ask(Request::SaveEdits {
                id: id.clone(),
                edits: Box::new(s.edits.clone()),
            })
        })
        .collect()
    }

    /// What kept edits from being written may be over: they are due at `now`.
    pub(super) fn edits_again(&mut self, now: Timestamp) {
        for again in self.saving.values_mut().filter_map(|s| s.again.as_mut()) {
            *again = (now, AGAIN_FIRST);
        }
    }

    /// The window closes: a drag ends as if let go, what is being typed is kept, what
    /// plays stops, and edits that could not be written are sent once more.
    pub(super) fn closing(&mut self, now: Timestamp) -> Vec<Cmd> {
        let mut out = self.end_held(now);
        out.extend(self.keep_typed(now));
        if self.playback.transport.playing {
            self.playback.transport.pause(now);
            out.push(self.sync(now));
        }
        self.edits_again(now);
        out
    }

    /// Clip `id`'s edits were kept beside it, or could not be.
    pub(super) fn edits_saved(&mut self, id: &str, saved: bool, now: Timestamp) -> Vec<Cmd> {
        // The last sent are in the file. Those that could not be kept stay here, and
        // only their first try is heard to fail.
        let mut heard = true;
        if let Some(s) = self.saving.get_mut(id) {
            if !saved {
                heard = s.asked == 0 || s.again.is_none();
                let wait = s
                    .again
                    .map_or(AGAIN_FIRST, |(_, waited)| (waited * 2).min(AGAIN_MOST));
                s.again = Some((now + wait, wait));
            }
            s.asked = s.asked.saturating_sub(1);
            if saved && s.asked == 0 {
                self.saving.remove(id);
            }
        }
        let e = self.editor.as_mut().filter(|e| e.id == id);
        if saved {
            if let Some(e) = e {
                e.unsaved = None;
            }
            return Vec::new();
        }
        if let Some(e) = e {
            e.unsaved.get_or_insert(now);
        }
        heard.then_some(Cmd::Cue(cue::FAILED)).into_iter().collect()
    }

    /// The service's answer to the request to export clip `id`: refused (one runs, or
    /// the clip is gone) ends it here.
    pub(super) fn export_answer(
        &mut self,
        id: &str,
        answer: &Response,
        now: Timestamp,
    ) -> Vec<Cmd> {
        let Response::Failed(why) = answer else {
            return Vec::new();
        };
        let open = self.editor.as_mut().filter(|e| e.id == id);
        if let Some(e) = open.filter(|e| e.exporting()) {
            e.export = None;
            e.ember = Some(now);
            e.disk_full = *why == Failure::DiskFull;
            return vec![Cmd::Cue(cue::FAILED)];
        }
        // Closed before the answer came.
        let closed = self.away.take_if(|(clip, x)| clip == id && x.job.is_none());
        if closed.is_some() {
            return vec![Cmd::Cue(cue::FAILED)];
        }
        Vec::new()
    }

    /// The service's status says how our export is going: the open clip's, or one
    /// whose clip was closed since, which is heard and copied all the same.
    pub(super) fn export_news(&mut self, status: &Status, now: Timestamp) -> Vec<Cmd> {
        let news = status.export.as_ref();
        let before = self.status.as_ref().map_or(0, |s| s.uptime_ms);
        if status.uptime_ms < before {
            let open = self.editor.as_mut().and_then(|e| e.export.as_mut());
            let closed = self.away.as_mut().map(|(_, x)| x);
            open.into_iter().chain(closed).for_each(Export::restarted);
        }
        let mut out = Vec::new();
        if let Some((clip, x)) = self.away.as_mut() {
            let shared = x.preset.is_some();
            match x.hear(clip, news, now) {
                Heard::Nothing => {}
                Heard::Done(made) => {
                    self.away = None;
                    out.extend(self.export_made(&made, shared));
                }
                Heard::Failed { .. } => {
                    self.away = None;
                    out.push(Cmd::Cue(cue::FAILED));
                }
                Heard::Stopped => self.away = None,
            }
        }
        let Some(e) = self.editor.as_mut() else {
            return out;
        };
        let Some(x) = e.export.as_mut() else {
            return out;
        };
        match x.hear(&e.id, news, now) {
            Heard::Nothing => {}
            Heard::Done(made) => {
                let shared = x.preset.is_some();
                e.made = Some(made.clone());
                // A render under a name one sent before had is not that one.
                self.trips.retain(|t| t.state == Sending::Running);
                e.copied = false;
                self.glint.trigger(now, GlintKind::Full, self.reduced);
                out.extend(self.export_made(&made, shared));
            }
            Heard::Failed { disk_full } => {
                e.export = None;
                e.ember = Some(now);
                e.disk_full = disk_full;
                out.push(Cmd::Cue(cue::FAILED));
            }
            Heard::Stopped => e.export = None,
        }
        out
    }

    /// An export is made: its cue, and a share goes straight on the clipboard, ready
    /// to paste.
    fn export_made(&self, made: &str, shared: bool) -> Vec<Cmd> {
        let mut out = vec![Cmd::Cue(EXPORT_CUE)];
        if shared && let Some(path) = self.clip_path(made) {
            out.push(Cmd::CopyFiles(vec![path]));
        }
        out
    }

    /// A click (or Enter) on one of the editor's targets; `None` for others.
    pub(super) fn editor_target(
        &mut self,
        target: Target,
        now: Timestamp,
        layout: &Layout,
        tokens: &Tokens,
    ) -> Option<Vec<Cmd>> {
        let fixed = !self.editor.as_ref()?.editable();
        Some(match target {
            Target::Mute(_) | Target::Volume(..) if fixed => vec![Cmd::Cue(cue::FAILED)],
            Target::Scrub(at) => {
                if let Some(cmds) = self.film_press(layout, tokens) {
                    return Some(cmds);
                }
                if let Some(e) = self.editor.as_mut() {
                    e.title = None;
                }
                let t = self.timeline_at(at, layout, tokens)?;
                let mut out = vec![self.playhead_to(t, now)];
                if self.select_piece(t, layout) {
                    out.push(Cmd::Cue(cue::SELECT));
                }
                out
            }
            Target::Seek(at) => vec![self.seek_along(at, now)],
            Target::Tool(tool) => self.tool(tool, now),
            Target::ScaleTo(to) => self.choose_fill(to, now),
            // The selected piece's trim handle: its edge follows the hand.
            Target::Trim(tail) => {
                let e = self.editor.as_mut()?;
                let drag = edge_drag(e, e.selection()?, tail)?;
                e.begin(drag);
                Vec::new()
            }
            Target::TitleBar(i) => self.title_bar_press(i, layout, tokens),
            Target::TitleBox(i) => self.title_box_press(i, layout),
            Target::TitleSize(bigger) => self.title_size(bigger, now),
            Target::PieceSpeed(faster) => self.piece_speed(Some(faster), now),
            Target::PieceSpeedReset => self.piece_speed(None, now),
            Target::Transition(knob) => self.toggle_knob(knob),
            Target::TransitionBlend(blend) => self.set_blend(blend, now),
            Target::TransitionLength(longer) => self.step_transition(longer, now),
            Target::PiecePitch => {
                let i = self.editor.as_ref()?.selection()?;
                self.edit(now, cue::SELECT, |l, _| {
                    let keep = !l.pieces[i].keep_pitch;
                    l.set_keep_pitch(i, keep)
                })
            }
            Target::Aspect(aspect) => self.shape(Some(aspect), now),
            Target::Uncrop => self.shape(None, now),
            Target::Webcam => {
                let save = self.editor.as_mut().and_then(|e| e.toggle_webcam());
                let Some(save) = save else {
                    return Some(Vec::new());
                };
                let mut out = vec![Cmd::Ask(save), Cmd::Cue(cue::SELECT)];
                out.extend(self.edits_changed(now));
                out
            }
            Target::Export => self.render(),
            Target::ExportPanel | Target::ExportPage => {
                let setup = if target == Target::ExportPanel {
                    Setup::Panel
                } else {
                    Setup::Page
                };
                let open = !self.editor.as_ref()?.shows(setup);
                let keyboard = self.focus == Some(target);
                self.export_setup(setup, open, keyboard, now, tokens)
            }
            Target::RenderTo(n) => self.pick_destination(n, now),
            Target::Cap(i) => self.pick_cap(i),
            Target::OutFormat(codec) => self.out_format(codec),
            Target::OutSize(size) => self.out_step(Some(size), None),
            Target::OutRate(rate) => self.out_step(None, Some(rate)),
            Target::OutQuality(place) => self.out_quality(place),
            Target::Copy => {
                let path = self.made_path()?;
                self.copying = true;
                vec![Cmd::CopyFiles(vec![path])]
            }
            Target::Reveal => match self.made_path() {
                Some(path) => vec![Cmd::Reveal(path), Cmd::Cue(cue::SELECT)],
                None => Vec::new(),
            },
            Target::Send => self.send(),
            Target::Mute(i) => self.edit(now, cue::SELECT, |l, _| {
                let mut edit = l.track(i);
                edit.on = !edit.on;
                l.set_track(i, edit)
            }),
            Target::Volume(i, v) => {
                if let Some(e) = self.editor.as_mut() {
                    e.begin(Drag::Volume(i));
                }
                self.drag_volume(i, v)
            }
            Target::Crop => {
                let from = Self::on_picture(layout, self.pointer)?;
                let center = self.editor.as_ref()?.edits().crop()?.center();
                if let Some(e) = self.editor.as_mut() {
                    e.begin(Drag::Crop { from, center });
                }
                Vec::new()
            }
            _ => return None,
        })
    }

    /// The picture's shape chosen in the export panel: the whole picture
    /// (`None`) or a crop shape, kept where the crop was and how close. The shape
    /// the edits have already does nothing; one the destination holds back plays
    /// the failed cue; while a render runs nothing changes.
    fn shape(&mut self, shape: Option<Aspect>, now: Timestamp) -> Vec<Cmd> {
        let Some(e) = self.editor.as_ref() else {
            return Vec::new();
        };
        if e.exporting() {
            return Vec::new();
        }
        if self.locked_shape().is_some_and(|l| Some(l) != shape) {
            return vec![Cmd::Cue(cue::FAILED)];
        }
        let current = e.edits().crop().map(|k| Aspect::of(&k, e.frame()));
        let save = match (shape, current) {
            (None, None) => return Vec::new(),
            (Some(a), Some(Some(b))) if a == b => return Vec::new(),
            (None, Some(_)) => self.editor.as_mut().and_then(|e| e.uncrop()),
            (Some(a), _) => self.editor.as_mut().and_then(|e| e.toggle_aspect(a)),
        };
        let Some(save) = save else {
            return Vec::new();
        };
        let mut out = vec![Cmd::Ask(save), Cmd::Cue(cue::SELECT)];
        out.extend(self.edits_changed(now));
        out
    }

    /// The timeline time `at` (0 to 1) across the timeline in view, snapped to the
    /// frame grid and, with snapping on, to edges and markers within reach.
    pub(super) fn timeline_at(&self, at: f32, layout: &Layout, tokens: &Tokens) -> Option<u64> {
        let e = self.editor.as_ref()?;
        let film = layout.clips.player.as_ref()?.film;
        let (from, span) = e.window();
        let t = from + (f64::from(at) * span as f64).round() as u64;
        let reach = (tokens.layout.snap / film.w.max(1.0) * span as f64) as u64;
        Some(e.snapped(t, reach).min(e.edits().duration()))
    }

    /// Where `pointer` is on the picture, as fractions of it.
    fn on_picture(layout: &Layout, pointer: (f64, f64)) -> Option<(f64, f64)> {
        let picture = layout.clips.player.as_ref()?.picture;
        Some((
            (pointer.0 - picture.x) / picture.w.max(1.0),
            (pointer.1 - picture.y) / picture.h.max(1.0),
        ))
    }

    /// A track's volume follows the pointer: the drag's one undo step, heard now.
    fn drag_volume(&mut self, i: usize, v: f32) -> Vec<Cmd> {
        let Some(e) = self.editor.as_mut().filter(|e| e.drag.is_some()) else {
            return Vec::new();
        };
        e.drag_to(|l| {
            let mut edit = l.track(i);
            edit.volume = v;
            l.set_track(i, edit)
        });
        self.playback.mix.set_volume(i, v);
        vec![self.gains()]
    }

    /// The pointer moved with the button down on `pressed`; `None` when that is
    /// not the editor's.
    pub(super) fn editor_pointer(
        &mut self,
        pressed: Target,
        now: Timestamp,
        layout: &Layout,
        tokens: &Tokens,
    ) -> Option<Vec<Cmd>> {
        self.editor.as_ref()?;
        let (x, _) = self.pointer;
        if matches!(
            pressed,
            Target::Scrub(_) | Target::Trim(_) | Target::TitleBar(_)
        ) {
            self.pan_from(x, now, layout, tokens);
        }
        Some(match pressed {
            Target::Scrub(_) | Target::Trim(_) if self.piece_drag().is_some() => {
                self.drag_piece(x, now, layout, tokens)
            }
            Target::Scrub(_) => {
                let at = layout.clips.scrub_value(x);
                let t = self.timeline_at(at, layout, tokens)?;
                vec![self.playhead_to(t, now)]
            }
            Target::Volume(i, _) => self.drag_volume(i, layout.clips.volume_value(i, x)),
            Target::TitleBar(_) => {
                self.drag_title(x, now, layout, tokens);
                Vec::new()
            }
            Target::TitleBox(_) => {
                self.place_title(layout, tokens);
                Vec::new()
            }
            Target::Crop => {
                let at = Self::on_picture(layout, self.pointer)?;
                if let Some(e) = self.editor.as_mut() {
                    e.drag_crop(at);
                }
                Vec::new()
            }
            _ => return None,
        })
    }

    /// How fast the view moves with a drag held at `x`, past an end of the timeline
    /// shown: faster the further past, whole `layout.edge` from it.
    fn pan_from(&mut self, x: f64, now: Timestamp, layout: &Layout, tokens: &Tokens) {
        let Some(film) = layout.clips.player.as_ref().map(|p| p.film) else {
            return;
        };
        let past = (x - film.x - film.w).max(0.0) - (film.x - x).max(0.0);
        let rate = (past / tokens.layout.edge).clamp(-1.0, 1.0) * tokens.motion.touch.pan;
        if let Some(e) = self.editor.as_mut() {
            let since = e.pan.map_or(now, |(_, at)| at);
            e.pan = (rate != 0.0).then_some((rate, since));
        }
    }

    /// A drag held past an end of the timeline shown carries on into what is out of
    /// view: the view moves as long as it is held there, and what is dragged with
    /// it. The shell calls it each frame.
    pub fn pan_held(&mut self, now: Timestamp, layout: &Layout, tokens: &Tokens) -> Vec<Cmd> {
        let Some((pressed, e)) = self.pressed.zip(self.editor.as_mut()) else {
            return Vec::new();
        };
        let Some((rate, since)) = e.pan else {
            return Vec::new();
        };
        // One frame's worth at most the constant tier, so a long pause never jumps.
        let most = tokens.beats(tokens.tiers.constant.max_beats);
        let took = now.saturating_since(since).min(most);
        let beats = took.as_secs_f64() / tokens.beats(1.0).as_secs_f64();
        let moved = e.pan_by(rate * beats);
        e.pan = (moved || beats == 0.0).then_some((rate, now));
        if !moved {
            return Vec::new();
        }
        let out = self.editor_pointer(pressed, now, layout, tokens);
        out.unwrap_or_default()
    }

    /// The timeline's view moves by `dx` logical px (positive on, to what comes
    /// later) while the pointer is over it.
    pub(super) fn editor_pan(&mut self, dx: f64, layout: &Layout) {
        let Some(player) = layout.clips.player.as_ref() else {
            return;
        };
        let at = glint_ui::scene::Rect::new(self.pointer.0, self.pointer.1, 0.0, 0.0);
        if let Some(e) = self
            .editor
            .as_mut()
            .filter(|_| player.scrub.holds(&at, 0.0))
        {
            e.pan_by(dx / player.film.w.max(1.0));
        }
    }

    /// The button came up: a drag's change is saved. A carried piece lands in
    /// its place; one pressed and let go where it was puts the playhead there.
    pub(super) fn editor_release(&mut self, now: Timestamp) -> Vec<Cmd> {
        if let Some(e) = self.editor.as_mut() {
            e.pan = None;
        }
        if let Some(Drag::Move {
            piece,
            press_us,
            at_us,
            carried,
            ..
        }) = self.piece_drag()
        {
            let Some(e) = self.editor.as_mut() else {
                return Vec::new();
            };
            e.drag = None;
            if !carried {
                return vec![self.playhead_to(press_us, now)];
            }
            let slot = e.drop_slot(piece, press_us, at_us);
            return self.move_piece(piece, slot, now);
        }
        // A selected title's words pressed and let go where they were: typed.
        if let Some((
            Drag::Place {
                title,
                selected: true,
                carried: false,
                ..
            },
            _,
        )) = self.editor.as_ref().and_then(|e| e.drag)
        {
            self.type_title(title);
        }
        let Some(save) = self.editor.as_mut().and_then(|e| e.end_drag()) else {
            return Vec::new();
        };
        let mut out = vec![Cmd::Ask(save)];
        out.extend(self.edits_changed(now));
        out
    }

    /// The wheel over the player: over the timeline it zooms about the pointer;
    /// over a crop it zooms the crop. `None` elsewhere.
    pub(super) fn editor_scroll(
        &mut self,
        dy: f64,
        now: Timestamp,
        layout: &Layout,
        tokens: &Tokens,
    ) -> Option<Vec<Cmd>> {
        let player = layout.clips.player.as_ref()?;
        // Full screen, only the clip plays: nothing of the edit moves unseen.
        if self.bare() {
            return Some(Vec::new());
        }
        let notches = -dy / (tokens.layout.row * WHEEL_ROWS).max(1.0);
        // Shift: along the timeline, as everywhere.
        if self.held.shift && self.editor.is_some() {
            self.editor_pan(dy, layout);
            return Some(Vec::new());
        }
        let (x, y) = self.pointer;
        let inside =
            |r: glint_ui::scene::Rect| x >= r.x && x < r.x + r.w && y >= r.y && y < r.y + r.h;
        if inside(player.scrub) {
            let lane = player.film;
            let e = self.editor.as_mut()?;
            let anchor = e.t_of(x, lane);
            e.zoom_by(ZOOM_STEP.powf(notches), anchor, lane);
            return Some(Vec::new());
        }
        if inside(player.picture) {
            let e = self.editor.as_mut()?;
            let before = e.edits().crop();
            let save = e.zoom_crop(notches);
            if e.edits().crop() == before {
                return None;
            }
            let mut out: Vec<Cmd> = save.map(Cmd::Ask).into_iter().collect();
            out.extend(self.edits_changed(now));
            return Some(out);
        }
        None
    }

    /// Once a frame while the editor is open: at a cut the player jumps, in a gap
    /// it waits, and the timeline keeps the playhead in view.
    pub(super) fn editor_frame(&mut self, now: Timestamp, tokens: &Tokens) -> Vec<Cmd> {
        let at = self.playback.transport.position(now);
        let playing = self.playback.transport.playing;
        let opened = self.clips.opened.as_ref();
        let leaving = opened.is_some_and(|o| o.closing.is_some());
        if let Some(e) = self.editor.as_mut() {
            e.at_us = e.grid.snap(us(at));
            e.panel_motion.tick(now);
            e.page_motion.tick(now);
            e.look_frame(leaving, now, tokens, self.reduced);
        }
        let mut out = Vec::new();
        // Playing over a dissolve's cut: the second decoder already plays the
        // piece after it, and the first runs on into the piece before's source.
        // They trade places rather than each seeking.
        let swap = self.editor.as_mut().and_then(|e| {
            let stretch = e.feed(at).stretch();
            match (playing, stretch, e.synced, e.other_synced) {
                (true, (true, now_on), Some((true, was)), Some((other, true, _)))
                    if Some(stretch) != e.synced && other == now_on =>
                {
                    e.other_synced = Some((was, true, 0));
                    Some(())
                }
                _ => None,
            }
        });
        if swap.is_some() {
            std::mem::swap(&mut self.player_frame, &mut self.other_frame);
            out.push(Cmd::Player(Playing::Swap));
        }
        out.extend(self.crossing(now));
        let Some(e) = self.editor.as_mut() else {
            return out;
        };
        if !playing {
            return out;
        }
        // Held, the view is the hand's.
        if self.pressed.is_none() {
            e.follow(us(at));
        }
        if e.synced == Some(e.feed(at).stretch()) {
            return out;
        }
        out.push(self.sync(now));
        out
    }

    /// What shows at the playhead besides the piece playing.
    pub fn look(&self, now: Timestamp) -> Look {
        let at = us(self.playback.transport.position(now));
        self.editor
            .as_ref()
            .map_or_else(Look::default, |e| e.edits().look(at))
    }

    /// Where the second decoder should be at `now`: the crossing piece's moment,
    /// kept within the clip. `None` outside a dissolve.
    pub fn other_position(&self, now: Timestamp) -> Option<Duration> {
        let e = self.editor.as_ref()?;
        let with = self.look(now).with?;
        let last = e.source_us.saturating_sub(e.grid.frame_us());
        Some(Duration::from_micros(with.source_us.min(last)))
    }

    /// The second decoder and the fades, each frame. In a dissolve the
    /// crossing piece plays on the second decoder; while a dissolve is near, it
    /// waits where the dissolve starts, so its first pictures are ready. Each
    /// decoder's loudness follows the pictures on equal-power curves.
    fn crossing(&mut self, now: Timestamp) -> Vec<Cmd> {
        let at = us(self.playback.transport.position(now));
        let playing = self.playback.transport.playing;
        let speed = self.playback.transport.speed;
        let look = self.look(now);
        let Some(e) = self.editor.as_ref() else {
            return Vec::new();
        };
        let edits = e.edits();
        let last = e.source_us.saturating_sub(e.grid.frame_us());
        let want = look
            .with
            .map(|w| (w.index, w.source_us.min(last), playing))
            .or_else(|| {
                // A dissolve starting soon, while playing.
                let soon = e.knobs().into_iter().find_map(|k| {
                    let (a, _) = k.span.filter(|_| k.between)?;
                    let ahead = a.checked_sub(at)?;
                    (playing && ahead <= OTHER_PREROLL_US).then_some(a)
                })?;
                let w = edits.look(soon).with?;
                Some((w.index, w.source_us.min(last), false))
            });
        let order = want.map(|(i, source, p)| {
            let piece = edits.pieces.get(i).copied().unwrap_or_default();
            let pct = piece.speed() as f32 / 100.0;
            Playing::Other {
                position: Duration::from_micros(source),
                playing: p,
                speed: speed * pct,
                tape: if piece.keep_pitch { 1.0 } else { pct },
            }
        });
        let key = want.map(|(i, s, p)| (i, p, if p { 0 } else { s }));
        let was = e.other_synced;
        let mut out = Vec::new();
        if key != was {
            if was.map(|k| k.0) != key.map(|k| k.0) {
                self.other_frame = None;
            }
            out.push(Cmd::Player(order.unwrap_or(Playing::OtherOff)));
            // It may only open now, after the volumes were sent.
            if was.is_none() {
                out.push(self.gains());
            }
        }
        let Some(e) = self.editor.as_mut() else {
            return out;
        };
        e.other_synced = key;
        let quarter = std::f32::consts::FRAC_PI_2;
        let w = look.with.map_or(0.0, |w| w.weight);
        let dark = (quarter * look.black).cos();
        let fade = (dark * (quarter * w).cos(), dark * (quarter * w).sin());
        let at_rest = fade == (1.0, 0.0) && e.faded != fade;
        if at_rest
            || (fade.0 - e.faded.0).abs() > FADE_STEP
            || (fade.1 - e.faded.1).abs() > FADE_STEP
        {
            e.faded = fade;
            out.push(Cmd::Player(Playing::Fade {
                this: fade.0,
                other: fade.1,
            }));
        }
        out
    }

    /// Whether the export panel can be drawn: its clip open on Clips
    /// and not closing. Whether it shows is its own spring's.
    pub(crate) fn export_panel_live(&self) -> bool {
        self.tab == Tab::Clips && self.editor.is_some() && self.clips.showing().is_some()
    }

    /// Whether something on the timeline is dragged that its readout follows:
    /// the playhead scrubbed, a piece's edge trimmed, or a piece
    /// carried far enough to move.
    pub(super) fn dragging_timeline(&self) -> bool {
        self.tab == Tab::Clips
            && matches!(self.pressed, Some(Target::Scrub(_) | Target::Trim(_)))
            && self.editor.as_ref().is_some_and(|e| match e.drag {
                None | Some((Drag::Head { .. } | Drag::Tail { .. }, _)) => true,
                Some((Drag::Move { carried, .. }, _)) => carried,
                Some(_) => false,
            })
    }

    /// What a drag on the timeline is at, for its readout: the
    /// playhead while scrubbed, the edge a trim moves, or where a carried piece
    /// will land, timeline µs; and whether it holds to an edge or a marker there.
    /// `None` while nothing on the timeline is dragged.
    pub fn dragged_at(&self, now: Timestamp) -> Option<(u64, bool)> {
        if !self.dragging_timeline() {
            return None;
        }
        let e = self.editor.as_ref()?;
        let edge = |piece: usize, tail: bool| {
            let span = e.edits().spans().get(piece).copied()?;
            let at = if tail { span.end } else { span.start };
            Some((at, e.holds(at, Some(piece))))
        };
        match e.drag {
            Some((Drag::Head { piece, .. }, _)) => edge(piece, false),
            Some((Drag::Tail { piece, .. }, _)) => edge(piece, true),
            Some((
                Drag::Move {
                    piece,
                    press_us,
                    at_us,
                    ..
                },
                _,
            )) => Some((e.drop_at(piece, e.drop_slot(piece, press_us, at_us)), false)),
            Some(_) => None,
            None => {
                let at = us(self.playback.transport.position(now));
                Some((at, e.holds(at, None)))
            }
        }
    }

    /// Whether the editor still moves at `now`: the export settling, the share panel
    /// or the export page on its way in or out, or the picture to or from the edges.
    pub(super) fn editor_animating(&self, tokens: &Tokens, now: Timestamp) -> bool {
        let Some(e) = self.editor.as_ref() else {
            return false;
        };
        let failed = match self.sending() {
            Some(Sending::Failed(at)) => Some(at),
            _ => None,
        };
        e.panel_motion.moving(now)
            || e.page_motion.moving(now)
            || e.looking(now)
            || e.pan.is_some()
            || [e.ember, e.unsaved, failed]
                .into_iter()
                .flatten()
                .any(|at| now.saturating_since(at) < tokens.beats(tokens.motion.export.ember_beats))
            || e.export.and_then(|x| x.done_at).is_some_and(|at| {
                now.saturating_since(at) < glint_ui::motions::export_settle::length(tokens)
            })
    }
}

/// Piece `i`'s head (or, `tail`, its tail) taken to be trimmed: where it
/// is as the drag begins.
fn edge_drag(e: &Editor, i: usize, tail: bool) -> Option<Drag> {
    let edits = e.edits();
    let span = *edits.spans().get(i)?;
    let piece = *edits.pieces.get(i)?;
    Some(if tail {
        Drag::Tail {
            piece: i,
            to_us: piece.to_us,
            end_us: span.end,
        }
    } else {
        Drag::Head {
            piece: i,
            from_us: piece.from_us,
            start_us: span.start,
        }
    })
}

/// Where an arrow goes from the control at `at` among `order`, the panel's
/// controls in reading order. Left and Right walk the order round, as
/// Tab does. Up and Down go to the nearest row that way, to its control nearest
/// across, so Down from a destination lands on the shape under it; past the top
/// or bottom row they stay. With nothing focused, the first (or, going back, the
/// last). `None` with no controls.
pub(crate) fn arrow_step(
    order: &[(glint_ui::scene::Rect, Target)],
    at: Option<usize>,
    key: Key,
) -> Option<usize> {
    let n = order.len();
    if n == 0 {
        return None;
    }
    let back = matches!(key, Key::Left | Key::Up);
    let Some(i) = at else {
        return Some(if back { n - 1 } else { 0 });
    };
    match key {
        Key::Left => return Some((i + n - 1) % n),
        Key::Right => return Some((i + 1) % n),
        _ => {}
    }
    let (cx, cy) = order[i].0.center();
    // How far a control's row is that way; rows are a pixel apart at least.
    let ahead = |r: &glint_ui::scene::Rect| {
        let dy = r.center().1 - cy;
        let dy = if back { -dy } else { dy };
        (dy > 1.0).then_some(dy)
    };
    let row = order
        .iter()
        .filter_map(|(r, _)| ahead(r))
        .fold(f64::INFINITY, f64::min);
    if !row.is_finite() {
        return Some(i);
    }
    order
        .iter()
        .enumerate()
        .filter(|(_, (r, _))| ahead(r).is_some_and(|dy| dy - row < 1.0))
        .min_by(|(_, (a, _)), (_, (b, _))| {
            (a.center().0 - cx)
                .abs()
                .total_cmp(&(b.center().0 - cx).abs())
        })
        .map(|(j, _)| j)
}
