//! The editor, pure: the open clip's edit list and its undo
//! history, the timeline's view (zoom, scroll, snapping), what plays at each
//! timeline time, the crop being framed, and the export under way.
//!
//! The player plays the timeline: its transport runs in timeline time, and each
//! moment maps to a place in the clip ([`Editor::feed`]). Within a piece the
//! decoder runs on; at a cut it is told to jump; in a gap the picture is black and
//! the sound silent.
//!
//! Every change is one undo step and is sent to the service to keep beside the
//! clip. A drag (a volume, the crop) is one step however far it goes.

use std::time::Duration;

use glint_core::clock::Timestamp;
use glint_core::config::TrackRole;
use glint_core::edits::{
    Aspect, CropKey, EditList, Fill, Grid, History, Span, Spot, Stretch, Title, TrackEdit, snap,
};
use glint_core::ipc::{ExportState, ExportStatus, Failure, Request};
use glint_core::library::{ClipId, Entry};
use glint_core::peaks::Peaks;
use glint_core::presets::{Ladder, Preset};
use glint_core::share::{self, Picture as Shape};
use glint_core::tokens::Tokens;
use glint_ui::motion::{Rest, Spring};
use glint_ui::scene::{Picture, Rect};

/// Closest the timeline zooms: the whole timeline across the view, times this.
/// Past it a frame is wider than a filmstrip tile and nothing more is seen.
pub const ZOOM_MAX: f64 = 64.0;
/// One wheel notch zooms by this.
pub const ZOOM_STEP: f64 = 1.25;
/// One wheel notch over the picture zooms the crop by this.
pub const CROP_ZOOM_STEP: f64 = 1.1;

/// An editing action with a key and, for most, a button.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tool {
    /// Take the last change back (Ctrl+Z).
    Undo,
    /// Put it back (Ctrl+Shift+Z, Ctrl+Y).
    Redo,
    /// Split the piece at the playhead (C).
    Razor,
    /// Snapping on or off (S).
    Snap,
    /// A marker at the playhead, or none (M).
    Marker,
    /// The piece starts at the playhead (I).
    In,
    /// The piece ends at the playhead (O).
    Out,
    /// Take the piece out, leaving a gap; in a gap, close it (Delete).
    Lift,
    /// Take the piece out and close up (Shift+Delete).
    Ripple,
    /// A title at the playhead, its words typed now (Ctrl+T).
    Title,
    /// The picture stretched to 16:9 without its black bars, or as recorded (W).
    Scale,
}

/// What the player should be doing at a timeline time.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Feed {
    /// Showing piece `index`, at `source` in the clip.
    Piece {
        /// Which piece.
        index: usize,
        /// Where in the clip.
        source: Duration,
    },
    /// A gap: black and silent. `hold` is where the clip was before it.
    Gap {
        /// The piece after the gap.
        before: usize,
        /// Where the decoder waits meanwhile.
        hold: Duration,
    },
    /// Past the end.
    End {
        /// Where the clip was at the end.
        hold: Duration,
    },
}

impl Feed {
    /// Where the decoder should be.
    pub fn source(self) -> Duration {
        match self {
            Feed::Piece { source, .. } => source,
            Feed::Gap { hold, .. } | Feed::End { hold } => hold,
        }
    }

    /// The stretch it is in: the decoder is told to jump when this changes.
    pub fn stretch(self) -> (bool, usize) {
        match self {
            Feed::Piece { index, .. } => (true, index),
            Feed::Gap { before, .. } => (false, before),
            Feed::End { .. } => (false, usize::MAX),
        }
    }
}

/// What the shell read for the open clip.
#[derive(Clone, Debug, PartialEq)]
pub struct Loaded {
    /// The clip.
    pub id: ClipId,
    /// The edit list saved beside it, if there is one; or why it cannot be read.
    pub edits: Result<Option<EditList>, String>,
    /// Its waveform peaks, if any.
    pub peaks: Option<Peaks>,
    /// Its webcam file's picture size, if it has one.
    pub webcam: Option<(u32, u32)>,
    /// What its own file says of it, where its sidecar says no length: one lost, or
    /// never written.
    pub measured: Option<Entry>,
}

/// The edit list beside a clip, as reading its file went: `None` where its folder
/// answers and has no such file; the reason where there is one that cannot be read or
/// was not understood (a newer Glint's, or damaged), or its drive is away.
pub fn saved_edits(read: std::io::Result<String>) -> Result<Option<EditList>, String> {
    match read {
        Ok(text) => glint_core::schema::load::<EditList>(&text)
            .map(|l| Some(l.value))
            .map_err(|e| e.to_string()),
        Err(e) if glint_core::fsx::not_there(&e) => Ok(None),
        Err(e) => Err(e.to_string()),
    }
}

/// An export the editor asked for.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Export {
    /// The newest job the service's status showed when it was asked for: only a
    /// later one is this export.
    pub after: Option<u64>,
    /// The service's job number, once its status shows it.
    pub job: Option<u64>,
    /// How far, 0 to 1.
    pub share: f32,
    /// When it finished well (the settle and glint play from here).
    pub done_at: Option<Timestamp>,
    /// It ended without a file.
    pub failed: bool,
    /// For a share: the preset's place among the presets; `None` for a
    /// file, as edited or in another format.
    pub preset: Option<usize>,
    /// A share's encode under way, from 1 (the ladder may need more than one).
    pub attempt: u32,
}

impl Export {
    /// Just asked for, after job `newest`; a share to the `preset`th preset.
    pub fn asked(newest: Option<u64>, preset: Option<usize>) -> Self {
        Self {
            after: newest,
            job: None,
            share: 0.0,
            done_at: None,
            failed: false,
            preset,
            attempt: u32::from(preset.is_some()),
        }
    }

    /// One already running when its clip opens, as the status shows it; `None` when
    /// it does not run.
    pub fn found(news: &ExportStatus, preset: Option<usize>) -> Option<Self> {
        let ExportState::Running(share) = news.state else {
            return None;
        };
        Some(Self {
            job: Some(news.job),
            share,
            attempt: news.attempt,
            ..Self::asked(None, preset)
        })
    }

    /// The service was started again, and counts its jobs from the first: this one, not
    /// begun, may have any number; begun, it went with the service, so none is its.
    pub fn restarted(&mut self) {
        self.after = None;
        self.job = self.job.map(|_| u64::MAX);
    }

    /// Takes the status's export `news` in, and says what it means for this one, of
    /// `clip`.
    pub fn hear(&mut self, clip: &str, news: Option<&ExportStatus>, now: Timestamp) -> Heard {
        if self.done_at.is_some() {
            return Heard::Nothing;
        }
        let ours = |n: &&ExportStatus| {
            n.clip == clip && n.job > self.after.unwrap_or(0) && self.job.is_none_or(|j| j == n.job)
        };
        let Some(ours) = news.filter(ours) else {
            return match (self.job, news) {
                // Not in the status yet.
                (None, _) => Heard::Nothing,
                // Another since: this one ended unseen.
                (Some(job), Some(n)) if n.job > job => Heard::Stopped,
                // The service was started again, and knows of none: it went with it.
                (Some(_), _) => Heard::Failed { disk_full: false },
            };
        };
        self.job = Some(ours.job);
        match &ours.state {
            ExportState::Running(share) => {
                self.share = *share;
                self.attempt = ours.attempt;
                Heard::Nothing
            }
            ExportState::Done(made) => {
                self.share = 1.0;
                self.done_at = Some(now);
                Heard::Done(made.clone())
            }
            ExportState::Failed(why) => Heard::Failed {
                disk_full: *why == Failure::DiskFull,
            },
            ExportState::Cancelled => Heard::Stopped,
        }
    }
}

/// What the service's news means for an export.
#[derive(Clone, Debug, PartialEq)]
pub enum Heard {
    /// It runs on, or none of it is about this one.
    Nothing,
    /// It is made: its library id.
    Done(ClipId),
    /// It ended without a file.
    Failed {
        /// The drive had no room for it.
        disk_full: bool,
    },
    /// It was stopped, or ended unseen.
    Stopped,
}

/// A finished render's trip to the webhook.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Sending {
    /// On its way.
    Running,
    /// The webhook took it, at this time.
    Sent(Timestamp),
    /// It did not, at this time: its button stays warm until it is sent again.
    Failed(Timestamp),
}

/// A render sent to the webhook. It is the app's, not its clip's editor's: the clip may
/// be closed, and another's sent, before the answer comes.
#[derive(Clone, Debug, PartialEq)]
pub struct Trip {
    /// The clip it is of.
    pub clip: ClipId,
    /// The render's library id.
    pub made: ClipId,
    /// Its file, as it was sent.
    pub path: std::path::PathBuf,
    /// How it goes.
    pub state: Sending,
}

/// Where a transition is set on the timeline: piece `piece`'s way in
/// (from the piece before it, or from black), or its way out to black.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Knob {
    /// Which piece.
    pub piece: usize,
    /// Its way out, not in.
    pub out: bool,
}

/// A knob as the timeline shows it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct KnobAt {
    /// Which.
    pub knob: Knob,
    /// Its timeline time: the cut, or the piece's edge beside black.
    pub at_us: u64,
    /// Between two pieces (a dissolve can cross them), not beside black.
    pub between: bool,
    /// Its transition as it plays: the timeline it takes, start and end.
    pub span: Option<(u64, u64)>,
}

/// A drag that is one undo step.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Drag {
    /// A track's volume.
    Volume(usize),
    /// The crop, from where the pointer went down (fractions of the picture) and
    /// the crop's centre then.
    Crop {
        /// Pointer at the press.
        from: (f64, f64),
        /// Centre at the press.
        center: (f64, f64),
    },
    /// The selected piece's left edge, from where it was at the press.
    Head {
        /// Which piece.
        piece: usize,
        /// Its head then, source µs.
        from_us: u64,
        /// Its start then, timeline µs.
        start_us: u64,
    },
    /// Its right edge.
    Tail {
        /// Which piece.
        piece: usize,
        /// Its tail then, source µs.
        to_us: u64,
        /// Its end then, timeline µs.
        end_us: u64,
    },
    /// A title carried along the timeline, or its start or end moved.
    Title {
        /// Which title, as it is now.
        title: usize,
        /// What moves: its start (`Some(false)`), its end (`Some(true)`), or all
        /// of it.
        edge: Option<bool>,
        /// Where the pointer went down, timeline µs.
        press_us: u64,
        /// Its start and end then.
        was: (u64, u64),
    },
    /// A title moved about the picture.
    Place {
        /// Which title.
        title: usize,
        /// Pointer at the press, fractions of the frame.
        from: (f64, f64),
        /// Its middle then.
        was: (f64, f64),
        /// It was selected before the press: let go where it was, its words are
        /// typed.
        selected: bool,
        /// It has gone far enough from the press to be a move, not a click.
        carried: bool,
    },
    /// The selected piece carried along the timeline: nothing changes
    /// until it is let go.
    Move {
        /// Which piece.
        piece: usize,
        /// Where the pointer went down, screen x.
        press_x: f64,
        /// And on the timeline, µs.
        press_us: u64,
        /// Where it is now, timeline µs.
        at_us: u64,
        /// It has gone far enough from the press to be a move, not a click.
        carried: bool,
    },
}

/// A title's words being typed: the title as it will be, shown as it is
/// typed. Enter keeps it as one step; Escape drops it.
#[derive(Clone, Debug, PartialEq)]
pub struct TitleDraft {
    /// Which title; `None` for a new one.
    pub index: Option<usize>,
    /// The title with the words typed so far.
    pub title: Title,
    /// Nothing typed yet: the first key replaces its words.
    pub fresh: bool,
}

/// Where an edit's title's drawn words are kept among the pictures, by what they
/// say. Its size is not part of it, so a resized title keeps showing
/// while it is drawn again.
pub fn title_key(words: &str) -> String {
    // FNV-1a: the same key in every process and build.
    let hash = words.bytes().fold(0xcbf2_9ce4_8422_2325_u64, |h, b| {
        (h ^ u64::from(b)).wrapping_mul(0x0100_0000_01b3)
    });
    format!("\0title:{hash:016x}")
}

/// Where title `title`'s words land on `frame` (the picture, or its crop), drawn
/// `drawn` px: its height in the frame, at the drawing's shape.
pub fn title_rect(title: &Title, frame: Rect, drawn: (u32, u32)) -> Rect {
    let h = title.tall() * frame.h;
    let w = h * f64::from(drawn.0) / f64::from(drawn.1.max(1));
    let (x, y) = title.top_left((frame.w, frame.h), (w, h));
    Rect::new(frame.x + x, frame.y + y, w, h)
}

/// The open clip's editor.
#[derive(Clone, Debug)]
pub struct Editor {
    /// The selected title: its size steps, it is moved, Delete takes it.
    pub title: Option<usize>,
    /// A title's words being typed.
    pub drafting: Option<TitleDraft>,
    /// The playhead's timeline time at the last frame, µs: which titles the
    /// picture shows, to take the pointer.
    pub at_us: u64,
    /// The transition menu, open on this knob.
    pub knob: Option<Knob>,
    /// The clip.
    pub id: ClipId,
    /// The edits and their history.
    pub history: History<EditList>,
    /// The clip's frames.
    pub grid: Grid,
    /// The clip's length, µs.
    pub source_us: u64,
    /// The clip's picture size.
    pub clip_frame: (u32, u32),
    /// The webcam file's picture size, once read; `None` without one.
    pub webcam_frame: Option<(u32, u32)>,
    /// The clip's black bars, as its film shows them so far ([`Bgra::bars`]): the
    /// least of any picture, as a dark one seems to have more.
    ///
    /// [`Bgra::bars`]: glint_core::media::Bgra::bars
    pub bars: Option<(f64, f64)>,
    /// The source picture's size at the last frame.
    sourced: (u32, u32),
    /// What of it shows, and in what shape, once it rests: as of the last frame.
    toward: Framing,
    /// Its way there, while it moves.
    looking: Option<[Spring; 5]>,
    /// What of it showed at the last frame.
    look: Framing,
    /// The player shows the webcam file's pictures.
    pub showing_webcam: bool,
    /// Edits snap to edges and markers.
    pub snapping: bool,
    /// 1 shows the whole timeline; more is closer.
    pub zoom: f64,
    /// Timeline time at the view's left edge, µs (when zoomed).
    pub view_us: u64,
    /// Keyframe pictures for the filmstrip, by clip time (µs), in order.
    pub film: Vec<(u64, Picture)>,
    /// The video file the filmstrip is read from (the clip's or its webcam's).
    pub film_from: Option<std::path::PathBuf>,
    /// The clip's waveform peaks.
    pub peaks: Option<Peaks>,
    /// What the clip's own file said of it, where the library knows no length.
    pub measured: Option<Entry>,
    /// The edit list beside the clip could not be read, and is being read once more.
    pub reading: bool,
    /// The edit list beside the clip was read (or there is none, or it cannot be).
    /// Nothing changes the edits before.
    pub loaded: bool,
    /// The edit list beside the clip is there but cannot be read, or its drive is
    /// away: nothing changes the edits, so none are saved over it.
    pub locked: bool,
    /// Edits made before the clip was closed, still on their way to that file as it
    /// opened: what is read of it may be older than they are.
    pub newer: Option<EditList>,
    /// The tools used before it was read, each with the playhead's timeline time
    /// then: they wait for it.
    pub early: Vec<(Tool, u64)>,
    /// The stretch the decoder was last sent to.
    pub synced: Option<(bool, usize)>,
    /// What the second decoder was last told: the piece, playing or not,
    /// and, while still, where.
    pub other_synced: Option<(usize, bool, u64)>,
    /// The fades last sent: the piece playing's and the crossing one's.
    pub faded: (f32, f32),
    /// The drag under way, and whether it has made its undo step yet.
    pub drag: Option<(Drag, bool)>,
    /// A drag held past the timeline's end: how fast its view moves, views a beat
    /// (back below 0), and when it last did.
    pub pan: Option<(f64, Timestamp)>,
    /// The piece selected on the timeline: its edges trim it, and it can
    /// be carried; delete takes it.
    pub selected: Option<usize>,
    /// The export asked for.
    pub export: Option<Export>,
    /// The last export or share of this clip finished while it was open, or on its way
    /// to the webhook as it opened: its library id, for copy, reveal and send.
    pub made: Option<ClipId>,
    /// When the last export failed: its button holds the warm ember until the next
    /// export.
    pub ember: Option<Timestamp>,
    /// The last export failed for want of room on the disk: the button says so.
    pub disk_full: bool,
    /// The edits could not be kept beside the clip, since then: the head row's
    /// button is warm until some are.
    pub unsaved: Option<Timestamp>,
    /// It is on the clipboard, to paste.
    pub copied: bool,
    /// The export panel is open: where the render goes, the picture's
    /// shape, and export. The crop shows on the picture, to be moved, only while
    /// it is.
    pub panel: bool,
    /// Its way out of the export button and back into it.
    pub panel_motion: crate::reveal::Reveal,
    /// The export page is open: where the render goes, the picture as
    /// it will be made, and how it is made, in place of the editor.
    pub page: bool,
    /// Its way in over the editor and back out.
    pub page_motion: crate::reveal::Reveal,
}

/// What shows of a source's pictures, and in what shape: left, top, right and bottom as
/// shares of it, and the width it is drawn at over its height.
type Framing = [f64; 5];

/// The crop of a picture `from` big, on one `to` big: its shape, closeness and centre
/// stay.
fn recrop(edits: &mut EditList, from: (u32, u32), to: (u32, u32)) {
    let crop = edits.crop().and_then(|k| {
        let aspect = Aspect::of(&k, from)?;
        Some(CropKey::framed(aspect, to, k.zoom(from), k.center()))
    });
    edits.set_crop(crop);
}

impl Editor {
    /// An editor for `entry`, with a fresh edit list until the saved one is read.
    /// The marker hotkey's markers start on it.
    pub fn new(entry: &Entry) -> Self {
        let source_us = entry.duration_ms * 1000;
        let mut edits = EditList::new(&entry.id, source_us, entry.tracks.len());
        let grid = Grid::new(entry.fps.max(1));
        edits.markers = entry
            .markers
            .iter()
            .map(|ms| grid.snap(ms * 1000))
            .collect();
        edits.tidy_to(Some(source_us));
        Self {
            id: entry.id.clone(),
            history: History::new(edits),
            grid,
            source_us,
            clip_frame: (entry.width, entry.height),
            webcam_frame: None,
            bars: None,
            sourced: (0, 0),
            toward: Framing::default(),
            looking: None,
            look: Framing::default(),
            showing_webcam: false,
            snapping: true,
            zoom: 1.0,
            view_us: 0,
            film: Vec::new(),
            film_from: None,
            peaks: None,
            measured: None,
            reading: false,
            loaded: false,
            locked: false,
            newer: None,
            early: Vec::new(),
            synced: None,
            other_synced: None,
            faded: (1.0, 0.0),
            drag: None,
            pan: None,
            selected: None,
            export: None,
            made: None,
            ember: None,
            disk_full: false,
            unsaved: None,
            copied: false,
            panel: false,
            panel_motion: crate::reveal::Reveal::default(),
            page: false,
            page_motion: crate::reveal::Reveal::default(),
            knob: None,
            title: None,
            drafting: None,
            at_us: 0,
        }
    }

    /// The selected title, while it still exists.
    pub fn title_selection(&self) -> Option<usize> {
        self.title.filter(|i| *i < self.edits().titles.len())
    }

    /// The titles the picture shows at timeline `t`, each with its place among
    /// the titles (`None`: a new one being typed) and how much of it shows: as
    /// the export shows the frame there (at its middle), but the selected one
    /// whole anywhere in its stretch, so it can be seen and moved. A title being
    /// typed shows whole, with what has been typed.
    pub fn shown_titles(&self, t: u64) -> Vec<(Option<usize>, Title, f32)> {
        let edits = self.edits();
        let typed = self.drafting.as_ref();
        let chosen = self.title_selection();
        let middle = t + self.grid.frame_us() / 2;
        let mut out: Vec<(Option<usize>, Title, f32)> = edits
            .titles
            .iter()
            .enumerate()
            .filter(|(i, title)| {
                typed.is_none_or(|d| d.index != Some(*i)) && !title.words.trim().is_empty()
            })
            .map(|(i, title)| {
                let inside = (title.from_us..title.to_us).contains(&t);
                let shown = match chosen {
                    Some(c) if c == i && inside => 1.0,
                    _ => title.shown(middle),
                };
                (Some(i), title.clone(), shown)
            })
            .filter(|(.., shown)| *shown > 0.0)
            .collect();
        if let Some(d) = typed {
            out.push((d.index, d.title.clone(), 1.0));
        }
        out
    }

    /// Where a title's edge dragged to timeline `t` lands: the frame grid, then
    /// (snapping on) the nearest edge, marker or `playhead` within `reach`.
    pub fn snapped_title(&self, t: u64, reach: u64, playhead: u64) -> u64 {
        self.snapped_to(t, reach, Some(playhead))
    }

    /// Every knob, in timeline order: each cut between two pieces, and
    /// each piece's edge beside black.
    pub fn knobs(&self) -> Vec<KnobAt> {
        let edits = self.edits();
        let spans = edits.spans();
        let mut out = Vec::new();
        for (i, span) in spans.iter().enumerate() {
            let (into, outgoing) = edits.meets(i);
            let between = edits.joined(i);
            let into_span = match into {
                glint_core::edits::Meet::Cut => None,
                glint_core::edits::Meet::Black(d) => Some((span.start, span.start + d)),
                glint_core::edits::Meet::Dissolve(h) => {
                    Some((span.start.saturating_sub(h), span.start + h))
                }
            };
            out.push(KnobAt {
                knob: Knob {
                    piece: i,
                    out: false,
                },
                at_us: span.start,
                between,
                span: into_span,
            });
            if !edits.joined(i + 1) {
                let out_span = match outgoing {
                    glint_core::edits::Meet::Black(d) => Some((span.end - d, span.end)),
                    _ => None,
                };
                out.push(KnobAt {
                    knob: Knob {
                        piece: i,
                        out: true,
                    },
                    at_us: span.end,
                    between: false,
                    span: out_span,
                });
            }
        }
        out
    }

    /// The transition a knob sets, as the edits hold it.
    pub fn transition(&self, knob: Knob) -> Option<glint_core::edits::Transition> {
        let p = self.edits().pieces.get(knob.piece)?;
        Some(if knob.out { p.out } else { p.into })
    }

    /// The edits as they stand.
    pub fn edits(&self) -> &EditList {
        self.history.now()
    }

    /// The size of the picture as edited, before its crop: its source's, or what that is
    /// stretched to.
    pub fn frame(&self) -> (u32, u32) {
        self.edits().frame(self.source())
    }

    /// The size of the pictures the export reads: the webcam file's when it is
    /// chosen and known, else the clip's.
    fn source(&self) -> (u32, u32) {
        match self.webcam_frame {
            Some(w) if self.edits().webcam => w,
            _ => self.clip_frame,
        }
    }

    /// What the picture is stretched to, if it is.
    pub fn filled(&self) -> Option<Fill> {
        self.edits().stretch().map(|s| s.to)
    }

    /// Whether the picture is stretched, or the clip's film shows that it was squeezed
    /// from 16:9.
    pub fn scales(&self) -> bool {
        let squeezed = |bars| Stretch::squeezed(bars, self.clip_frame);
        self.filled().is_some() || !self.edits().webcam && self.bars.is_some_and(squeezed)
    }

    /// The clip's picture stretched to `to` without its black bars, or as recorded. A
    /// crop keeps its shape, closeness and centre; one undo step.
    pub fn stretch(&mut self, to: Option<Fill>) -> Option<Request> {
        if self.edits().webcam {
            return None;
        }
        let source = self.clip_frame;
        let bars = self.bars.unwrap_or_default();
        let stretch = match to {
            Some(to) => Some(Stretch::over(bars, source, to)?),
            None => None,
        };
        let from = self.frame();
        self.change(|e, _| {
            let changed = e.set_stretch(stretch);
            recrop(e, from, e.frame(source));
            changed
        })
    }

    /// What of its source's pictures is to show: all of it, as recorded, where the clip
    /// is `leaving` for its card, which shows it so.
    fn goal(&self, leaving: bool) -> Framing {
        let stretch = self.edits().stretch().filter(|_| !leaving);
        let part = stretch.map_or(CropKey::WHOLE, |s| s.part);
        let (w, h) = if leaving { self.source() } else { self.frame() };
        let shape = f64::from(w) / f64::from(h.max(1));
        [part.x, part.y, part.x + part.w, part.y + part.h, shape]
    }

    /// Once a frame: a picture stretched otherwise sets off for its new edges and
    /// shape, from where it is. Another source's is there at once.
    pub fn look_frame(&mut self, leaving: bool, now: Timestamp, tokens: &Tokens, reduced: bool) {
        let to = self.goal(leaving);
        if self.sourced != self.source() || reduced {
            self.looking = None;
        } else if to != self.toward {
            let params = tokens.spring(tokens.motion.export.page_spring);
            let from = self.toward;
            let mut springs = self
                .looking
                .unwrap_or_else(|| from.map(|v| Spring::new(params, Rest::UNIT, v)));
            for (spring, v) in springs.iter_mut().zip(to) {
                spring.retarget(now, v);
            }
            self.looking = Some(springs);
        }
        (self.sourced, self.toward) = (self.source(), to);
        if !self.looking(now) {
            self.looking = None;
        }
        self.look = self.looking.map_or(to, |s| s.map(|s| s.value(now)));
    }

    /// Whether the picture is on its way to other edges or another shape.
    pub fn looking(&self, now: Timestamp) -> bool {
        let moving = |s: &[Spring; 5]| !s.iter().all(|s| s.is_settled(now));
        self.looking.as_ref().is_some_and(moving)
    }

    /// What shows now; another source's pictures wait for no frame.
    fn look(&self) -> Framing {
        if self.sourced == self.source() {
            self.look
        } else {
            self.goal(false)
        }
    }

    /// The part of a picture that shows, as `[u0, v0, u1, v1]`.
    pub fn shown_part(&self) -> [f64; 4] {
        let [u0, v0, u1, v1, _] = self.look();
        [u0, v0, u1, v1].map(|v| v.clamp(0.0, 1.0))
    }

    /// The picture's shape as it shows, width over height; `None` before its size is
    /// known.
    pub fn shape(&self) -> Option<f64> {
        let (w, h) = self.source();
        (w > 0 && h > 0).then(|| self.look()[4])
    }

    /// The clip's or the webcam file's pictures. A crop keeps its shape,
    /// closeness and centre on the other pictures; one undo step.
    pub fn toggle_webcam(&mut self) -> Option<Request> {
        let webcam = self.webcam_frame?;
        let on = !self.edits().webcam;
        let from = self.frame();
        let to = if on { webcam } else { self.clip_frame };
        self.change(|e, _| {
            let changed = e.set_webcam(on);
            recrop(e, from, e.frame(to));
            changed
        })
    }

    /// The timeline's length.
    pub fn duration(&self) -> Duration {
        Duration::from_micros(self.edits().duration())
    }

    /// The clip's length and shape are `entry`'s, read from its file: the library had
    /// none, and the timeline was empty. Its tracks, as the peaks beside it name them: a
    /// mix repeats the others, and is not heard over them.
    pub fn measure(&mut self, mut entry: Entry) {
        let named = self
            .peaks
            .iter()
            .flat_map(|p| &p.tracks)
            .map(|(role, _)| *role);
        let several = entry.tracks.len() > 1;
        for (track, role) in entry.tracks.iter_mut().zip(named) {
            track.role = role;
            track.derived = several && role == TrackRole::Mix;
        }
        let fresh = Self::new(&entry);
        self.history = fresh.history;
        self.grid = fresh.grid;
        self.source_us = fresh.source_us;
        self.clip_frame = fresh.clip_frame;
        self.measured = Some(entry);
    }

    /// Where the clip ends, where it is known: edits held to a length of nothing would
    /// all go.
    fn end(&self) -> Option<u64> {
        Some(self.source_us).filter(|us| *us > 0)
    }

    /// The edit list saved beside the clip was read: it replaces the fresh one,
    /// with no undo step (there was nothing to undo yet). One that cannot be read
    /// locks the edits.
    pub fn take_saved(&mut self, saved: Result<Option<EditList>, String>) {
        self.loaded = true;
        self.locked = saved.is_err();
        if let Ok(Some(mut edits)) = saved {
            edits.source.clone_from(&self.id);
            edits.tidy_to(self.end());
            if edits.tracks.len() < self.edits().tracks.len() {
                edits
                    .tracks
                    .resize(self.edits().tracks.len(), TrackEdit::default());
            }
            self.history = History::new(edits);
        }
    }

    /// Whether the edits can change: once the saved ones are read.
    pub fn editable(&self) -> bool {
        self.loaded && !self.locked
    }

    fn save(&self) -> Request {
        Request::SaveEdits {
            id: self.id.clone(),
            edits: Box::new(self.edits().clone()),
        }
    }

    /// Changes the edits with `change`: one undo step, saved. Returns the request
    /// to send, if anything changed. A drag under way ends with it, what it made
    /// kept and saved here: going on, it would fold into this step, or move another
    /// piece than the one it took.
    pub fn change(&mut self, change: impl FnOnce(&mut EditList, Grid) -> bool) -> Option<Request> {
        if !self.editable() {
            return None;
        }
        let mut next = self.edits().clone();
        if !change(&mut next, self.grid) {
            return None;
        }
        next.tidy_to(self.end());
        self.history.push(next).then(|| self.stepped())
    }

    /// Takes the last change back; a drag under way ends, as in [`Self::change`].
    pub fn undo(&mut self) -> Option<Request> {
        self.history.undo().then(|| self.stepped())
    }

    /// Puts the last undone change back.
    pub fn redo(&mut self) -> Option<Request> {
        self.history.redo().then(|| self.stepped())
    }

    /// The history took a step: no drag goes on over it.
    fn stepped(&mut self) -> Request {
        self.drag = None;
        self.save()
    }

    /// A drag begins, where the edits can change.
    pub fn begin(&mut self, drag: Drag) {
        self.drag = self.editable().then_some((drag, false));
    }

    /// The drag moves: the first move makes its undo step, later ones amend it.
    pub fn drag_to(&mut self, change: impl FnOnce(&mut EditList) -> bool) {
        let Some((drag, stepped)) = self.drag else {
            return;
        };
        let mut next = self.edits().clone();
        if !change(&mut next) {
            return;
        }
        if stepped {
            self.history.amend(next);
        } else if self.history.push(next) {
            self.drag = Some((drag, true));
        }
    }

    /// The drag ends: what it changed is saved.
    pub fn end_drag(&mut self) -> Option<Request> {
        let (_, stepped) = self.drag.take()?;
        stepped.then(|| self.save())
    }

    /// The drag is called off: what it held is back as it was taken, and nothing is
    /// saved. Whether it had changed anything.
    pub fn call_off(&mut self) -> bool {
        self.pan = None;
        let stepped = self.drag.take().is_some_and(|(_, stepped)| stepped);
        stepped && self.history.forget()
    }

    /// What plays at timeline time `t`.
    pub fn feed(&self, t: Duration) -> Feed {
        let us = u64::try_from(t.as_micros()).unwrap_or(u64::MAX);
        let edits = self.edits();
        let held = |i: usize| {
            Duration::from_micros(
                edits
                    .pieces
                    .get(i)
                    .map_or(0, |p| p.to_us.saturating_sub(self.grid.frame_us())),
            )
        };
        match edits.at(us) {
            Spot::Piece { index, source_us } => Feed::Piece {
                index,
                source: Duration::from_micros(source_us),
            },
            Spot::Gap { before } => Feed::Gap {
                before,
                hold: before.checked_sub(1).map_or(Duration::ZERO, held),
            },
            Spot::End => Feed::End {
                hold: edits
                    .pieces
                    .len()
                    .checked_sub(1)
                    .map_or(Duration::ZERO, held),
            },
        }
    }

    /// Where an edit at timeline `t` lands: the frame grid, then (snapping on) the
    /// nearest edge or marker within `reach`.
    pub fn snapped(&self, t: u64, reach: u64) -> u64 {
        self.snapped_to(t, reach, None)
    }

    /// [`Self::snapped`], with `playhead` among what it snaps to, if given.
    fn snapped_to(&self, t: u64, reach: u64, playhead: Option<u64>) -> u64 {
        let t = self.grid.snap(t);
        if !self.snapping {
            return t;
        }
        let edits = self.edits();
        let mut targets = edits.edges();
        for m in &edits.markers {
            targets.extend(edits.timeline_of(*m));
        }
        targets.extend(playhead);
        snap(t, &targets, reach)
    }

    /// Whether timeline `t` lies on something a drag snaps to, snapping on: another
    /// piece's edge or a marker, for piece `piece`'s edge; for the playhead
    /// (`None`), an edge inside the timeline or a marker. A snap guide shows there.
    pub fn holds(&self, t: u64, piece: Option<usize>) -> bool {
        if !self.snapping {
            return false;
        }
        let edits = self.edits();
        let edge = edits
            .spans()
            .iter()
            .enumerate()
            .any(|(i, s)| Some(i) != piece && (s.start == t || s.end == t));
        let marker = edits
            .markers
            .iter()
            .any(|m| edits.timeline_of(*m).contains(&t));
        let inside = piece.is_some() || (t != 0 && t != edits.duration());
        (edge || marker) && inside
    }

    /// The selected piece, while it still exists.
    pub fn selection(&self) -> Option<usize> {
        self.selected.filter(|i| *i < self.edits().pieces.len())
    }

    /// The piece a tool acts on: the selected one, else the one under timeline
    /// `t` (or the gap's next piece, `false`).
    pub fn acted_on(&self, t: u64) -> Option<(usize, bool)> {
        self.selection()
            .map(|i| (i, true))
            .or_else(|| self.piece_at(t))
    }

    /// Where piece `piece`'s edge dragged to timeline `t` lands: the frame grid,
    /// then (snapping on) the nearest other edge, marker or `playhead` within
    /// `reach`. Its own edges are not targets, so it does not stick where it was.
    pub fn snapped_edge(&self, t: u64, reach: u64, piece: usize, playhead: u64) -> u64 {
        let t = self.grid.snap(t);
        if !self.snapping {
            return t;
        }
        let edits = self.edits();
        let spans = edits.spans();
        let mut targets: Vec<u64> = vec![0];
        for (i, span) in spans.iter().enumerate() {
            if i != piece {
                targets.extend([span.start, span.end]);
            }
        }
        for m in &edits.markers {
            targets.extend(edits.timeline_of(*m));
        }
        if let Some(own) = spans.get(piece) {
            targets.retain(|x| *x != own.start && *x != own.end);
        }
        targets.push(playhead);
        snap(t, &targets, reach)
    }

    /// The place in the order piece `piece` lands when carried from timeline
    /// `press_us` to `at_us`: past every other piece whose middle its middle has
    /// passed.
    pub fn drop_slot(&self, piece: usize, press_us: u64, at_us: u64) -> usize {
        let spans = self.edits().spans();
        let Some(own) = spans.get(piece) else {
            return piece;
        };
        let middle = |s: &Span| (s.start + s.end) as f64 / 2.0;
        let carried = middle(own) + at_us as f64 - press_us as f64;
        spans
            .iter()
            .enumerate()
            .filter(|(i, s)| *i != piece && middle(s) < carried)
            .count()
    }

    /// Where a carried piece would land, timeline µs, as the pieces stand: the
    /// end of the one before its place, or the start of the timeline.
    pub fn drop_at(&self, piece: usize, slot: usize) -> u64 {
        let spans = self.edits().spans();
        let others: Vec<_> = spans
            .iter()
            .enumerate()
            .filter(|(i, _)| *i != piece)
            .map(|(_, s)| *s)
            .collect();
        match slot.checked_sub(1).and_then(|k| others.get(k)) {
            Some(before) => before.end,
            None => 0,
        }
    }

    /// The piece under timeline `t`, or the gap's next piece.
    pub fn piece_at(&self, t: u64) -> Option<(usize, bool)> {
        match self.edits().at(t) {
            Spot::Piece { index, .. } => Some((index, true)),
            Spot::Gap { before } => Some((before, false)),
            Spot::End => None,
        }
    }

    // ---- the view -------------------------------------------------------------

    /// The window of the timeline in view: its start and length, µs.
    pub fn window(&self) -> (u64, u64) {
        let total = self.edits().duration().max(1);
        let span = ((total as f64 / self.zoom.max(1.0)) as u64).max(1);
        let from = self.view_us.min(total.saturating_sub(span));
        (from, span)
    }

    /// Where timeline time `t` is across `lane`.
    pub fn x_of(&self, t: u64, lane: Rect) -> f64 {
        let (from, span) = self.window();
        lane.x + (t as f64 - from as f64) / span as f64 * lane.w
    }

    /// The timeline time at `x` across `lane`, inside the timeline.
    pub fn t_of(&self, x: f64, lane: Rect) -> u64 {
        let (from, span) = self.window();
        let f = ((x - lane.x) / lane.w.max(1.0)).clamp(0.0, 1.0);
        (from as f64 + f * span as f64).round() as u64
    }

    /// Zooms by `factor` keeping timeline time `anchor` where it is on screen.
    pub fn zoom_by(&mut self, factor: f64, anchor: u64, lane: Rect) {
        let x = self.x_of(anchor, lane);
        self.zoom = (self.zoom * factor).clamp(1.0, ZOOM_MAX);
        let (_, span) = self.window();
        let f = ((x - lane.x) / lane.w.max(1.0)).clamp(0.0, 1.0);
        self.view_us = anchor.saturating_sub((f * span as f64) as u64);
        let (from, _) = self.window();
        self.view_us = from;
    }

    /// Scrolls so timeline time `t` is in view (the playhead while playing), with
    /// most of the view ahead of it the way it left.
    pub fn follow(&mut self, t: u64) {
        let (from, span) = self.window();
        if t < from || t >= from + span {
            let lead = if t < from { span - span / 8 } else { span / 8 };
            self.view_us = t.saturating_sub(lead);
            let (from, _) = self.window();
            self.view_us = from;
        }
    }

    /// Moves the view `by` of its own length along the timeline, kept inside it.
    /// Whether it moved: at either end, or showing all of it, it does not.
    pub fn pan_by(&mut self, by: f64) -> bool {
        let (from, span) = self.window();
        self.view_us = (from as f64 + by * span as f64).round().max(0.0) as u64;
        (self.view_us, _) = self.window();
        self.view_us != from
    }

    /// The filmstrip picture for clip time `source_us`: the keyframe at or before.
    pub fn film_at(&self, source_us: u64) -> Option<&Picture> {
        let i = self.film.partition_point(|(t, _)| *t <= source_us);
        self.film.get(i.checked_sub(1)?).map(|(_, p)| p)
    }

    /// Track `track`'s waveform across `columns` columns of the view, 0 to 1 each
    /// on a decibel scale from `floor_db` ([`level`]), as the export will sound
    /// (its volume; nothing when it is off).
    pub fn waveform(&self, track: usize, columns: usize, floor_db: f64) -> Vec<f32> {
        let Some(peaks) = &self.peaks else {
            return Vec::new();
        };
        let Some((_, values)) = peaks.tracks.get(track) else {
            return Vec::new();
        };
        let edit = self.edits().track(track);
        let gain = if edit.on { edit.volume } else { 0.0 };
        let bucket_us =
            (f64::from(peaks.bucket_frames) * 1e6 / f64::from(peaks.rate.max(1))).max(1.0);
        let (from, span) = self.window();
        let step = span as f64 / columns.max(1) as f64;
        (0..columns)
            .map(|c| {
                let t0 = from as f64 + c as f64 * step;
                // A few looks across the column, so a short loud moment shows.
                let looks = ((step / bucket_us).ceil() as usize).clamp(1, 16);
                let mut most = 0u16;
                for k in 0..looks {
                    let t = (t0 + step * (k as f64 + 0.5) / looks as f64) as u64;
                    if let Spot::Piece { source_us, .. } = self.edits().at(t) {
                        let b = (source_us as f64 / bucket_us) as usize;
                        most = most.max(values.get(b).copied().unwrap_or(0));
                    }
                }
                level(
                    f64::from(most) / f64::from(u16::MAX) * f64::from(gain),
                    floor_db,
                )
            })
            .collect()
    }

    // ---- the crop -------------------------------------------------------------

    /// The crop's shape, if there is one.
    pub fn aspect(&self) -> Option<Aspect> {
        Aspect::of(&self.edits().crop()?, self.frame())
    }

    /// Crops to `aspect`, keeping where the crop was and how close; the same
    /// aspect again removes the crop.
    pub fn toggle_aspect(&mut self, aspect: Aspect) -> Option<Request> {
        let frame = self.frame();
        let current = self.edits().crop();
        let same = current.and_then(|k| Aspect::of(&k, frame)) == Some(aspect);
        self.change(|e, _| {
            let next = if same {
                None
            } else {
                let (zoom, center) =
                    current.map_or((1.0, (0.5, 0.5)), |k| (k.zoom(frame), k.center()));
                Some(CropKey::framed(aspect, frame, zoom, center))
            };
            e.set_crop(next)
        })
    }

    /// The whole picture again: the crop is taken off. `None` when there
    /// is none.
    pub fn uncrop(&mut self) -> Option<Request> {
        self.edits().crop()?;
        self.change(|e, _| e.set_crop(None))
    }

    /// How open the export panel is at `now`: 0 closed into its
    /// button, 1 open, a little past either end while it settles.
    pub fn panel_open(&self, now: Timestamp) -> f64 {
        self.panel_motion.value(self.panel, now)
    }

    /// Whether `setup`, the share panel or the export page, is open.
    pub fn shows(&self, setup: crate::app::Setup) -> bool {
        match setup {
            crate::app::Setup::Panel => self.panel,
            crate::app::Setup::Page => self.page,
        }
    }

    /// How far the export page has come in over the editor, 0 to 1.
    pub fn page_open(&self, now: Timestamp) -> f64 {
        self.page_motion.value(self.page, now)
    }

    /// The crop on the picture drawn at `video`.
    pub fn crop_on(&self, video: Rect) -> Option<Rect> {
        let k = self.edits().crop()?;
        Some(Rect::new(
            video.x + k.x * video.w,
            video.y + k.y * video.h,
            k.w * video.w,
            k.h * video.h,
        ))
    }

    /// The crop follows the pointer, now at `at` (fractions of the picture).
    pub fn drag_crop(&mut self, at: (f64, f64)) {
        let Some((Drag::Crop { from, center }, _)) = self.drag else {
            return;
        };
        let frame = self.frame();
        self.drag_to(|e| {
            let Some(k) = e.crop() else {
                return false;
            };
            let Some(aspect) = Aspect::of(&k, frame) else {
                return false;
            };
            let to = (center.0 + at.0 - from.0, center.1 + at.1 - from.1);
            e.set_crop(Some(CropKey::framed(aspect, frame, k.zoom(frame), to)))
        });
    }

    /// The crop closer (`notches` > 0) or wider, about its centre. In a drag it is part
    /// of it: saved as that is let go, and taken back with it.
    pub fn zoom_crop(&mut self, notches: f64) -> Option<Request> {
        let frame = self.frame();
        let zoom = |e: &mut EditList| {
            let Some(k) = e.crop() else {
                return false;
            };
            let Some(aspect) = Aspect::of(&k, frame) else {
                return false;
            };
            let zoom = k.zoom(frame) * CROP_ZOOM_STEP.powf(notches);
            e.set_crop(Some(CropKey::framed(aspect, frame, zoom, k.center())))
        };
        if self.drag.is_some() {
            self.drag_to(zoom);
            return None;
        }
        self.change(|e, _| zoom(e))
    }

    // ---- the export -----------------------------------------------------------

    /// The export request for the edits as they stand. `newest` is the newest
    /// export job the service's status shows now.
    pub fn export_request(&mut self, newest: Option<u64>) -> Request {
        self.export = Some(Export::asked(newest, None));
        self.ember = None;
        Request::Export {
            id: self.id.clone(),
            edits: Box::new(self.edits().clone()),
        }
    }

    /// Asks for a share of the edits as they stand to `preset` (the `index`th, or
    /// `None` for a file in another format), fitted to it by `ladder`; the
    /// newest job the status showed is `newest`.
    pub fn share_request(
        &mut self,
        newest: Option<u64>,
        index: Option<usize>,
        preset: &Preset,
        ladder: &Ladder,
    ) -> Request {
        self.export = Some(Export::asked(newest, index));
        self.ember = None;
        Request::Share {
            id: self.id.clone(),
            edits: Box::new(self.edits().clone()),
            preset: Box::new(preset.clone()),
            ladder: Box::new(ladder.clone()),
        }
    }

    /// Whether the service would refuse a share of the edits to `preset`: longer
    /// than it allows, or a cap too small for the length. The picture plays no
    /// part in either, so the clip's frame stands in for it.
    pub fn refused(&self, preset: &Preset, ladder: &Ladder) -> bool {
        let (width, height) = self.frame();
        let picture = Shape {
            width,
            height,
            fps: self.grid.fps(),
        };
        let seconds = self.edits().duration() as f64 / 1e6;
        share::first(preset, ladder, picture, seconds).is_err()
    }

    /// What an export of the edits makes: its width and height, px,
    /// and frames per second. As edited (`preset` `None`): the crop's size, or the
    /// frame's, at the clip's rate. To a preset: the crop its shape holds the
    /// picture to, then the first encode a share tries; `None` when the
    /// preset cannot take the edits.
    pub fn makes(&self, preset: Option<&Preset>, ladder: &Ladder) -> Option<(u32, u32, u32)> {
        let frame = self.frame();
        let crop = match preset {
            Some(p) => share::crop(p, self.edits(), frame),
            None => self.edits().crop(),
        };
        let (width, height) = crop.map_or(frame, |k| {
            let (_, _, w, h) = k.pixels(frame);
            (w, h)
        });
        let fps = self.grid.fps();
        let Some(preset) = preset else {
            return Some((width, height, fps));
        };
        let picture = Shape { width, height, fps };
        let seconds = self.edits().duration() as f64 / 1e6;
        let first = share::first(preset, ladder, picture, seconds).ok()?;
        Some((first.width, first.height, first.fps))
    }

    /// Whether an export runs.
    pub fn exporting(&self) -> bool {
        self.export
            .is_some_and(|e| e.done_at.is_none() && !e.failed)
    }
}

/// A peak's height in a waveform lane, 0 to 1: its level in dBFS placed between
/// `floor_db` (0) and full scale (1). Game sound sits far below full scale, so a
/// linear lane would be all but flat; on this scale -36 dBFS is a quarter of a lane
/// from a -48 dB floor, and halving the volume lowers it by 6 dB.
pub fn level(amplitude: f64, floor_db: f64) -> f32 {
    if amplitude <= 0.0 {
        return 0.0;
    }
    let db = 20.0 * amplitude.log10();
    ((db - floor_db) / -floor_db).clamp(0.0, 1.0) as f32
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The waveform floor the built-in tokens use.
    const FLOOR: f64 = -48.0;
    use glint_core::edits::Piece;
    use glint_core::library::Track;

    fn entry() -> Entry {
        Entry {
            id: "Clips/Halo/a.mp4".into(),
            duration_ms: 10_000,
            width: 1920,
            height: 1080,
            fps: 50,
            tracks: vec![
                Track {
                    role: TrackRole::Game,
                    name: "Halo".into(),
                    derived: false,
                },
                Track {
                    role: TrackRole::Mic,
                    name: "Mic".into(),
                    derived: false,
                },
            ],
            markers: vec![4_000],
            ..Entry::default()
        }
    }

    /// The clip open, with no edits saved beside it.
    fn editor() -> Editor {
        let mut e = Editor::new(&entry());
        e.take_saved(Ok(None));
        e
    }

    /// The picture goes to its new edges and shape from wherever it is, and another
    /// source's pictures, or reduced motion, have theirs at once.
    #[test]
    fn a_stretched_picture_moves_without_a_jump() {
        let tokens = Tokens::builtin();
        let at = |ms: u64| Timestamp::from_nanos(ms * 1_000_000);
        let mut e = editor();
        e.bars = Some((0.125, 0.0));
        e.webcam_frame = Some((640, 480));
        let close = |a: Framing, b: Framing| a.iter().zip(b).all(|(a, b)| (a - b).abs() < 0.02);
        e.look_frame(false, at(0), &tokens, false);
        assert_eq!(e.look, [0.0, 0.0, 1.0, 1.0, 16.0 / 9.0]);
        // To 21:9, then to 4:3 half way there, then back as recorded.
        let mut was = e.look;
        for (start, to) in [
            (0, Some(Fill::Shape(21, 9))),
            (60, Some(Fill::Shape(4, 3))),
            (120, None),
        ] {
            assert!(e.stretch(to).is_some());
            e.look_frame(false, at(start), &tokens, false);
            assert!(close(e.look, was), "{start}: {:?} from {was:?}", e.look);
            assert!(e.looking(at(start)));
            e.look_frame(false, at(start + 60), &tokens, false);
            assert!(!close(e.look, was), "{start}: on its way");
            was = e.look;
        }
        e.look_frame(false, at(3_000), &tokens, false);
        assert_eq!(e.look, [0.0, 0.0, 1.0, 1.0, 16.0 / 9.0]);
        assert!(!e.looking(at(3_000)));
        // Reduced, then the webcam's pictures: each at once.
        assert!(e.stretch(Some(Fill::WIDE)).is_some());
        e.look_frame(false, at(4_000), &tokens, true);
        assert_eq!(e.shown_part(), [0.125, 0.0, 0.875, 1.0]);
        assert!(e.toggle_webcam().is_some());
        assert_eq!(e.shown_part(), [0.0, 0.0, 1.0, 1.0]);
        e.look_frame(false, at(4_010), &tokens, false);
        assert_eq!((e.shape(), e.looking(at(4_010))), (Some(4.0 / 3.0), false));
        assert!(e.stretch(Some(Fill::WIDE)).is_none(), "never the webcam's");
    }

    fn ms(n: u64) -> Duration {
        Duration::from_millis(n)
    }

    #[test]
    fn hotkey_markers_start_on_the_timeline_and_every_change_is_saved() {
        let mut e = editor();
        assert_eq!(e.edits().markers, vec![4_000_000]);
        let saved = e.change(|l, g| l.razor(3_000_000, g));
        assert!(matches!(saved, Some(Request::SaveEdits { .. })));
        assert_eq!(e.edits().pieces.len(), 2);
        assert_eq!(
            e.change(|l, g| l.razor(3_000_000, g)),
            None,
            "nothing to cut twice"
        );
        assert!(e.undo().is_some());
        assert_eq!(e.edits().pieces.len(), 1);
        assert!(e.redo().is_some());
        assert_eq!(e.edits().pieces.len(), 2);
        assert_eq!(e.redo(), None);
    }

    #[test]
    fn undo_and_redo_are_exact_over_many_steps() {
        let mut e = editor();
        let mut states = vec![e.edits().clone()];
        e.change(|l, g| l.razor(2_000_000, g));
        states.push(e.edits().clone());
        e.change(|l, g| l.razor(6_000_000, g));
        states.push(e.edits().clone());
        e.change(|l, _| l.lift(1));
        states.push(e.edits().clone());
        e.change(|l, g| l.trim_in(7_000_000, g));
        states.push(e.edits().clone());
        e.change(|l, _| {
            l.set_track(
                1,
                TrackEdit {
                    on: false,
                    volume: 0.4,
                },
            )
        });
        states.push(e.edits().clone());
        for want in states.iter().rev().skip(1) {
            assert!(e.undo().is_some());
            assert_eq!(e.edits(), want);
        }
        assert!(e.undo().is_none());
        for want in states.iter().skip(1) {
            assert!(e.redo().is_some());
            assert_eq!(e.edits(), want);
        }
    }

    #[test]
    fn a_drag_is_one_undo_step() {
        let mut e = editor();
        e.begin(Drag::Volume(0));
        for v in [0.9, 0.7, 0.5] {
            e.drag_to(|l| {
                l.set_track(
                    0,
                    TrackEdit {
                        on: true,
                        volume: v,
                    },
                )
            });
        }
        assert!(e.end_drag().is_some());
        assert_eq!(e.edits().track(0).volume, 0.5);
        e.undo();
        assert_eq!(
            e.edits().track(0).volume,
            1.0,
            "one step back is before the drag"
        );
        e.begin(Drag::Volume(0));
        assert_eq!(
            e.end_drag(),
            None,
            "a drag that moved nothing saves nothing"
        );
    }

    #[test]
    fn the_timeline_plays_pieces_jumps_at_cuts_and_holds_in_gaps() {
        let mut e = editor();
        e.change(|l, _| {
            l.pieces = vec![
                Piece {
                    gap_us: 0,
                    from_us: 1_000_000,
                    to_us: 3_000_000,
                    ..Default::default()
                },
                Piece {
                    gap_us: 500_000,
                    from_us: 6_000_000,
                    to_us: 8_000_000,
                    ..Default::default()
                },
            ];
            true
        });
        assert_eq!(e.duration(), ms(4_500));
        assert_eq!(
            e.feed(ms(500)),
            Feed::Piece {
                index: 0,
                source: ms(1_500)
            }
        );
        let gap = e.feed(ms(2_200));
        assert_eq!(gap.stretch(), (false, 1));
        assert_eq!(gap.source(), ms(2_980), "held on the piece's last frame");
        assert_eq!(
            e.feed(ms(2_600)),
            Feed::Piece {
                index: 1,
                source: ms(6_100)
            }
        );
        assert_eq!(e.feed(ms(9_000)).stretch(), (false, usize::MAX));
    }

    #[test]
    fn edits_snap_to_frames_and_when_on_to_edges_and_markers() {
        let mut e = editor();
        e.change(|l, g| l.razor(2_000_000, g));
        assert_eq!(e.snapped(2_030_000, 50_000), 2_000_000, "the cut");
        assert_eq!(e.snapped(3_990_000, 50_000), 4_000_000, "the marker");
        assert_eq!(e.snapped(3_000_000, 50_000), 3_000_000, "nothing near");
        e.snapping = false;
        assert_eq!(
            e.snapped(2_030_000, 50_000),
            2_040_000,
            "the frame grid only"
        );
    }

    #[test]
    fn zoom_keeps_its_anchor_and_follow_keeps_the_playhead_in_view() {
        let mut e = editor();
        let lane = Rect::new(100.0, 0.0, 1000.0, 40.0);
        assert_eq!(e.window(), (0, 10_000_000));
        assert_eq!(e.t_of(600.0, lane), 5_000_000);
        let x = e.x_of(7_000_000, lane);
        e.zoom_by(4.0, 7_000_000, lane);
        assert_eq!(e.window().1, 2_500_000);
        assert!(
            (e.x_of(7_000_000, lane) - x).abs() < 0.5,
            "the anchor stays put"
        );
        e.follow(1_000_000);
        let (from, span) = e.window();
        assert!(from <= 1_000_000 && 1_000_000 < from + span);
        e.zoom_by(1e9, 0, lane);
        assert_eq!(e.zoom, ZOOM_MAX);
        e.zoom_by(1e-9, 0, lane);
        assert_eq!(e.window(), (0, 10_000_000));
    }

    #[test]
    fn waveforms_follow_the_edit_and_the_track_settings() {
        let mut e = editor();
        // A peak per 0.5 s (24000 frames at 48 kHz): value = bucket index * 1000.
        e.peaks = Some(Peaks {
            bucket_frames: 24_000,
            rate: 48_000,
            tracks: vec![
                (TrackRole::Game, (0..20).map(|i| i * 1000).collect()),
                (TrackRole::Mic, vec![u16::MAX; 20]),
            ],
        });
        let full = e.waveform(0, 20, FLOOR);
        assert_eq!(full.len(), 20);
        assert!(full[19] > full[1]);
        e.change(|l, _| l.lift(0) | l.razor(5_000_000, Grid::new(50)) | l.lift(0));
        e.change(|l, _| {
            l.set_track(
                1,
                TrackEdit {
                    on: false,
                    volume: 1.0,
                },
            )
        });
        assert!(
            e.waveform(1, 10, FLOOR).iter().all(|v| *v == 0.0),
            "off: flat"
        );
        e.change(|l, _| {
            l.set_track(
                1,
                TrackEdit {
                    on: true,
                    volume: 0.5,
                },
            )
        });
        // Half volume is 6 dB down: an eighth of a 48 dB lane lower.
        let half = 1.0 - 20.0 * 0.5f64.log10().abs() / -FLOOR;
        assert!(
            e.waveform(1, 10, FLOOR)
                .iter()
                .all(|v| (f64::from(*v) - half).abs() < 1e-3),
            "{half}"
        );
    }

    #[test]
    fn the_lanes_are_a_decibel_scale_so_quiet_sound_shows() {
        assert_eq!(level(1.0, FLOOR), 1.0);
        assert_eq!(level(0.0, FLOOR), 0.0);
        assert_eq!(
            level(10f64.powf(-60.0 / 20.0), FLOOR),
            0.0,
            "below the floor"
        );
        // Game sound around -36 dBFS fills a quarter of the lane, not 1.6%.
        let quiet = level(10f64.powf(-36.0 / 20.0), FLOOR);
        assert!((f64::from(quiet) - 0.25).abs() < 1e-6, "{quiet}");
    }

    #[test]
    fn the_crop_toggles_by_aspect_moves_and_zooms_inside_the_picture() {
        let mut e = editor();
        assert!(e.toggle_aspect(Aspect::Tall).is_some());
        assert_eq!(e.aspect(), Some(Aspect::Tall));
        let video = Rect::new(0.0, 0.0, 1920.0, 1080.0);
        let r = e.crop_on(video).expect("crop");
        assert!((r.w / r.h - 9.0 / 16.0).abs() < 0.01);
        assert!((r.x + r.w / 2.0 - 960.0).abs() < 1.0, "centred");
        e.begin(Drag::Crop {
            from: (0.5, 0.5),
            center: e.edits().crop().unwrap().center(),
        });
        e.drag_crop((0.6, 0.5));
        e.drag_crop((2.0, 0.5));
        e.end_drag();
        let k = e.edits().crop().unwrap();
        assert!((k.x + k.w - 1.0).abs() < 1e-9, "kept inside the picture");
        assert!(e.zoom_crop(3.0).is_some());
        assert!(e.edits().crop().unwrap().zoom(e.frame()) > 1.3);
        e.undo();
        e.undo();
        assert_eq!(
            e.edits().crop().unwrap().center(),
            (0.5, 0.5),
            "the drag is one step"
        );
        assert!(
            e.toggle_aspect(Aspect::Tall).is_some(),
            "the same aspect: off"
        );
        assert!(e.edits().crop().is_none());
    }

    #[test]
    fn the_webcam_pictures_keep_the_crop_shape_and_are_one_undo_step() {
        let mut e = editor();
        assert_eq!(e.toggle_webcam(), None, "no webcam file");
        e.webcam_frame = Some((640, 480));
        e.toggle_aspect(Aspect::Square);
        assert!(e.toggle_webcam().is_some());
        assert!(e.edits().webcam);
        assert_eq!(e.frame(), (640, 480));
        assert_eq!(
            e.aspect(),
            Some(Aspect::Square),
            "square on the 4:3 pictures too"
        );
        let k = e.edits().crop().unwrap();
        assert!((k.w * 640.0 - k.h * 480.0).abs() < 1.0);
        e.undo();
        assert!(!e.edits().webcam);
        assert_eq!(e.aspect(), Some(Aspect::Square));
        assert_eq!(e.frame(), (1920, 1080));
    }

    #[test]
    fn a_saved_edit_list_replaces_the_fresh_one_without_an_undo_step() {
        let mut e = editor();
        let mut saved = EditList::new("elsewhere.mp4", 99_000_000, 1);
        saved.pieces[0].from_us = 1_000_000;
        e.take_saved(Ok(Some(saved)));
        assert!(e.loaded);
        assert_eq!(e.edits().source, "Clips/Halo/a.mp4");
        assert_eq!(
            e.edits().pieces[0].to_us,
            10_000_000,
            "kept inside the clip"
        );
        assert_eq!(e.edits().tracks.len(), 2);
        assert!(!e.history.can_undo());
    }

    /// Only a folder that answers says a clip has no edits: with its drive or share away
    /// they are unknown, never none, as the first change would then replace them.
    #[test]
    fn a_drive_that_is_away_is_no_word_of_the_clip_s_edits() {
        // Windows' "path not found", "not ready" and "network path not found".
        for away in [3, 21, 53] {
            let read = saved_edits(Err(std::io::Error::from_raw_os_error(away)));
            assert!(read.is_err(), "{away}: {read:?}");
        }
        let dir = tempfile::tempdir().expect("dir");
        let list = |folder: &str| {
            let path = dir.path().join(folder).join("a.edits.json");
            saved_edits(std::fs::read_to_string(path))
        };
        assert_eq!(list(""), Ok(None));
        if cfg!(windows) {
            assert!(list("unplugged").is_err());
        }
    }

    /// A lost clip's first track, a mix by its peaks, is not played over the tracks it
    /// mixes.
    #[test]
    fn a_measured_clip_s_mix_is_not_heard_twice() {
        let mut e = Editor::new(&Entry::bare("a.mp4", 0));
        let peaks = |role| (role, Vec::new());
        e.peaks = Some(Peaks {
            bucket_frames: 1,
            rate: 48_000,
            tracks: vec![peaks(TrackRole::Mix), peaks(TrackRole::Mic)],
        });
        e.measure(entry());
        let read = e.measured.iter().flat_map(|m| &m.tracks);
        let read: Vec<_> = read.map(|t| (t.role, t.derived)).collect();
        assert_eq!(read, [(TrackRole::Mix, true), (TrackRole::Mic, false)]);
        assert_eq!(e.duration(), ms(10_000));
    }

    /// A clip of unknown length: its saved edits stay as they are, through a change too,
    /// until the length is known.
    #[test]
    fn a_clip_of_unknown_length_keeps_its_saved_edits() {
        let mut e = Editor::new(&Entry {
            duration_ms: 0,
            ..entry()
        });
        let mut saved = EditList::new("a.mp4", 10_000_000, 2);
        saved.razor(4_000_000, Grid::new(50));
        e.take_saved(Ok(Some(saved)));
        assert_eq!(e.edits().pieces.len(), 2);
        assert!(e.toggle_aspect(Aspect::Square).is_some());
        assert_eq!(e.edits().pieces.len(), 2);
        assert_eq!(e.duration(), ms(10_000));
    }
}
