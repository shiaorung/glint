//! The clip editor in the app: keys, clicks, drags and the wheel
//! on the timeline, the picture and the panel, and the service's news of an export.
//! Every edit goes through [`Editor`]: one undo step, saved beside the clip; then
//! the transport, the mix and the player follow ([`App::edits_changed`]).

use std::path::{Path, PathBuf};
use std::time::Duration;

use glint_core::clock::Timestamp;
use glint_core::edits::{Aspect, Blend, EditList, Grid, Look, TITLE_US, Title, Transition};
use glint_core::ipc::{ExportState, Response, Status};
use glint_core::layout::ClipPaths;
use glint_core::library::path_of;
use glint_core::media::Codec;
use glint_core::presets::{Output, Preset};
use glint_core::tokens::Tokens;
use glint_player::TrackMix;
use glint_ui::motion::GlintKind;
use glint_ui::motions::EXPORT_CUE;
use glint_ui::scene::Picture;

use super::{App, Cmd, Key, Mods, Playing, Setup, Tab, cue};
use crate::editor::{Drag, Editor, Feed, Loaded, Sending, TitleDraft, Tool, ZOOM_STEP};
use crate::view::{Layout, Target};

/// Rows of scroll one wheel notch makes (the shell turns a notch into this many).
pub const WHEEL_ROWS: f64 = 1.5;

/// How far ahead of a dissolve the second decoder is sent to where it starts, µs:
/// enough for a seek and its first pictures.
const OTHER_PREROLL_US: u64 = 1_000_000;

/// The least change in a fade worth telling the player: half a percent.
const FADE_STEP: f32 = 0.005;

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
            Cmd::LoadFilm {
                video: video.to_path_buf(),
            },
            // Read each time, so an edit to the file shows without a restart.
            Cmd::LoadPresets,
        ]
    }

    /// What the shell read for the open clip.
    pub(super) fn take_loaded(&mut self, loaded: Loaded, now: Timestamp) -> Vec<Cmd> {
        let Some(e) = self.editor.as_mut().filter(|e| e.id == loaded.id) else {
            return Vec::new();
        };
        e.peaks = loaded.peaks;
        e.webcam_frame = loaded.webcam;
        e.take_saved(loaded.edits);
        self.edits_changed(now)
    }

    /// A filmstrip picture of `from` (a video file) at `at_us` in it.
    pub(super) fn take_film(&mut self, from: &Path, at_us: u64, picture: Picture) {
        let Some(e) = self.editor.as_mut() else {
            return;
        };
        if e.film_from.as_deref() != Some(from) {
            return;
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
                }
                out.push(Cmd::Player(Playing::Open {
                    path: video,
                    tracks,
                    pictures: webcam.then(|| pictures.clone()),
                }));
                out.push(Cmd::LoadFilm { video: pictures });
            }
        }
        out.push(self.gains());
        out.push(self.sync(now));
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

    /// Moves the playhead to timeline `t` and tells the player.
    fn playhead_to(&mut self, t: u64, now: Timestamp) -> Cmd {
        self.playback.transport.seek(Duration::from_micros(t), now);
        if let Some(e) = self.editor.as_mut() {
            e.at_us = t;
        }
        self.sync(now)
    }

    /// The playhead's timeline time, on the frame grid.
    fn playhead(&self, now: Timestamp) -> Option<u64> {
        let e = self.editor.as_ref()?;
        Some(e.grid.snap(us(self.playback.transport.position(now))))
    }

    /// A tool, from its key or its button.
    pub(super) fn tool(&mut self, tool: Tool, now: Timestamp) -> Vec<Cmd> {
        let Some(t) = self.playhead(now) else {
            return Vec::new();
        };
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
    /// scrubs.
    fn film_press(&mut self, layout: &Layout, tokens: &Tokens) -> Option<Vec<Cmd>> {
        let film = layout.clips.player.as_ref()?.film;
        let (x, y) = self.pointer;
        if y < film.y || y >= film.y + film.h {
            return None;
        }
        let e = self.editor.as_mut()?;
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
    /// stops the render running, wherever it was going.
    pub(super) fn render(&mut self) -> Vec<Cmd> {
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
        if self.tab != Tab::Clips || self.clips.opened.is_none() || self.clips.field.is_some() {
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

    /// Sends the last render to the webhook, unless it is on its way.
    fn send(&mut self) -> Vec<Cmd> {
        let Some(path) = self.made_path().filter(|_| self.webhook) else {
            return Vec::new();
        };
        let Some(e) = self.editor.as_mut() else {
            return Vec::new();
        };
        if e.sending == Some(Sending::Running) {
            return Vec::new();
        }
        e.sending = Some(Sending::Running);
        vec![Cmd::Send(path), Cmd::Cue(cue::CONFIRM)]
    }

    /// The webhook took the render, or not.
    pub(super) fn sent(&mut self, sent: bool, now: Timestamp) -> Vec<Cmd> {
        let reduced = self.reduced;
        let Some(e) = self.editor.as_mut() else {
            return Vec::new();
        };
        if e.sending != Some(Sending::Running) {
            return Vec::new();
        }
        if sent {
            e.sending = Some(Sending::Sent(now));
            self.glint.trigger(now, GlintKind::Full, reduced);
            vec![Cmd::Cue(EXPORT_CUE)]
        } else {
            e.sending = None;
            vec![Cmd::Cue(cue::FAILED)]
        }
    }

    /// The service's answer to the export request: refused (one runs, or the clip
    /// is gone) ends it here.
    pub(super) fn export_answer(&mut self, answer: &Response, now: Timestamp) -> Vec<Cmd> {
        let Some(e) = self.editor.as_mut() else {
            return Vec::new();
        };
        if matches!(answer, Response::Failed(_)) && e.exporting() {
            e.export = None;
            e.ember = Some(now);
            return vec![Cmd::Cue(cue::FAILED)];
        }
        Vec::new()
    }

    /// The service's status says how our export is going.
    pub(super) fn export_news(&mut self, status: &Status, now: Timestamp) -> Vec<Cmd> {
        let reduced = self.reduced;
        let Some(e) = self.editor.as_mut() else {
            return Vec::new();
        };
        let (Some(x), Some(news)) = (e.export.as_mut(), status.export.as_ref()) else {
            return Vec::new();
        };
        let ours = news.clip == e.id
            && news.job > x.after.unwrap_or(0)
            && x.job.is_none_or(|j| j == news.job);
        if !ours || x.done_at.is_some() {
            return Vec::new();
        }
        x.job = Some(news.job);
        match &news.state {
            ExportState::Running(share) => {
                x.share = *share;
                x.attempt = news.attempt;
                Vec::new()
            }
            ExportState::Done(made) => {
                x.share = 1.0;
                x.done_at = Some(now);
                let shared = x.preset.is_some();
                e.made = Some(made.clone());
                e.sending = None;
                self.glint.trigger(now, GlintKind::Full, reduced);
                let mut out = vec![Cmd::Cue(EXPORT_CUE)];
                // A share goes straight on the clipboard, ready to paste.
                if shared && let Some(path) = self.clip_path(made) {
                    out.push(Cmd::CopyFile(path));
                }
                out
            }
            ExportState::Failed(_) => {
                e.export = None;
                e.ember = Some(now);
                vec![Cmd::Cue(cue::FAILED)]
            }
            ExportState::Cancelled => {
                e.export = None;
                Vec::new()
            }
        }
    }

    /// A click (or Enter) on one of the editor's targets; `None` for others.
    pub(super) fn editor_target(
        &mut self,
        target: Target,
        now: Timestamp,
        layout: &Layout,
        tokens: &Tokens,
    ) -> Option<Vec<Cmd>> {
        self.editor.as_ref()?;
        Some(match target {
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
            Target::Tool(tool) => self.tool(tool, now),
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
            Target::Copy => match self.made_path() {
                Some(path) => vec![Cmd::CopyFile(path), Cmd::Cue(cue::CONFIRM)],
                None => Vec::new(),
            },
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
        let Some(e) = self.editor.as_mut() else {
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

    /// The button came up: a drag's change is saved. A carried piece lands in
    /// its place; one pressed and let go where it was puts the playhead there.
    pub(super) fn editor_release(&mut self, now: Timestamp) -> Vec<Cmd> {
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
        let notches = -dy / (tokens.layout.row * WHEEL_ROWS).max(1.0);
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
            let save = self.editor.as_mut()?.zoom_crop(notches)?;
            let mut out = vec![Cmd::Ask(save)];
            out.extend(self.edits_changed(now));
            return Some(out);
        }
        None
    }

    /// Once a frame while the editor is open: at a cut the player jumps, in a gap
    /// it waits, and the timeline keeps the playhead in view.
    pub(super) fn editor_frame(&mut self, now: Timestamp) -> Vec<Cmd> {
        let at = self.playback.transport.position(now);
        let playing = self.playback.transport.playing;
        if let Some(e) = self.editor.as_mut() {
            e.at_us = e.grid.snap(us(at));
            e.panel_motion.tick(now);
            e.page_motion.tick(now);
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
        e.follow(us(at));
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
        self.tab == Tab::Clips
            && self.editor.is_some()
            && self
                .clips
                .opened
                .as_ref()
                .is_some_and(|o| o.closing.is_none())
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

    /// Whether the editor still moves at `now`: the export settling, or the
    /// share panel or the export page on its way in or out.
    pub(super) fn editor_animating(&self, tokens: &Tokens, now: Timestamp) -> bool {
        let Some(e) = self.editor.as_ref() else {
            return false;
        };
        e.panel_motion.moving(now)
            || e.page_motion.moving(now)
            || e.ember.is_some_and(|at| {
                now.saturating_since(at) < tokens.beats(tokens.motion.export.ember_beats)
            })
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
