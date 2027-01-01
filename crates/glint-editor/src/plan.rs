//! What an export does, decided from the clip's index and the edit list
//! before any picture is read. Pure.
//!
//! - **Video.** Each piece of the edit becomes steps. A piece that starts on a
//!   keyframe is copied sample for sample. One that starts between keyframes
//!   re-encodes only up to the next keyframe, then copies (smart render). Clips
//!   have no B-frames, so a group of pictures cut short at its end still
//!   decodes and needs nothing re-encoded. A crop re-encodes everything (full
//!   render). Gaps are black frames.
//! - **Audio.** A track kept whole over a single piece at its recorded volume is
//!   copied packet for packet, its edit list placing it to the sample. Anything
//!   else is decoded, cut to the sample, mixed and encoded again.
//! - **Speed.** A piece at another speed is re-encoded whole: each frame
//!   out shows the picture of its moment, so pictures repeat (slower) or are
//!   skipped (faster). Its sound is retimed to the same length, its pitch kept or
//!   moved as the piece says.
//! - **Transitions.** Where pieces dissolve or dip, the frames either
//!   side of the cut are re-encoded, mixed with the other piece's pictures (more
//!   of its source, past its end or before its start) or with black. Their sounds
//!   cross or fade over the same frames.
//! - **Titles.** Frames under a title are re-encoded with its words laid
//!   over them, fading in and out; the shell draws the words, having the fonts.
//! - **Mode.** Passthrough when no frame is re-encoded, smart when some are, full
//!   when all are (a crop, or every piece at another speed).

use glint_core::edits::{EditList, Meet, Title};
use glint_core::media::{Bgra, Codec, RateControl};
use glint_core::peaks::Peaks;
use glint_encode::Settings;
use glint_mux::mp4::{AudioTrack, File, SampleInfo};

/// Microseconds per second.
const US: i64 = 1_000_000;

/// The least bitrate a re-encode is given, bit/s: small crops still look clean.
const MIN_BITRATE: u64 = 2_000_000;

/// How much of the picture is re-encoded.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    /// Every frame copied as it is.
    Passthrough,
    /// Only partial groups of pictures (and gaps) re-encoded.
    Smart,
    /// Every frame re-encoded: a crop, or nothing left to copy.
    Full,
}

/// One stretch of the export's video, in order.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Step {
    /// Source samples `from..to`, as they are.
    Copy {
        /// First sample.
        from: usize,
        /// Past the last sample.
        to: usize,
    },
    /// Source samples `from..to`, re-encoded, decoding from keyframe `decode_from`.
    Encode {
        /// The keyframe decoding starts at.
        decode_from: usize,
        /// First sample kept.
        from: usize,
        /// Past the last sample kept.
        to: usize,
    },
    /// Black frames.
    Black {
        /// How many.
        frames: u32,
    },
    /// Frames re-encoded from a run of pictures: a piece at another speed,
    /// or the frames of a transition, mixed.
    Run {
        /// Where its pictures come from.
        run: Run,
        /// Frames it puts in the export.
        frames: u32,
        /// What it is mixed with, if anything.
        mix: Option<Mix>,
    },
}

impl Step {
    /// Frames it puts in the export.
    pub fn frames(&self) -> u64 {
        match *self {
            Step::Copy { from, to } | Step::Encode { from, to, .. } => (to - from) as u64,
            Step::Black { frames } | Step::Run { frames, .. } => u64::from(frames),
        }
    }

    /// How long each of its frames lasts, ticks: at recorded speed as long as its sample
    /// of `samples` does, which is longer where the recorder missed frames; made ones,
    /// and a retimed piece's, `frame_ticks`.
    pub(crate) fn lengths(&self, samples: &[SampleInfo], frame_ticks: u32) -> Vec<u32> {
        match *self {
            Step::Copy { from, to } | Step::Encode { from, to, .. } => {
                samples[from..to].iter().map(|s| s.duration).collect()
            }
            Step::Run { run, frames, .. } if run.speed_pct == 100 => (0..u64::from(frames))
                .map(|k| samples[run.sample(k, samples, frame_ticks)].duration)
                .collect(),
            Step::Black { frames } | Step::Run { frames, .. } => {
                vec![frame_ticks; frames as usize]
            }
        }
    }
}

/// Where a run of frames takes its pictures. As recorded, frame `k` shows sample
/// `base + first + k`. At another speed it shows the sample its middle falls on, by the
/// samples' own times: `(2 (first + k) + 1) × speed_pct / 200` frames after `base`
/// starts. Counting samples would run ahead of the sound wherever the recorder missed
/// frames. Either is kept within the file, so a run past an end of it holds its first
/// or last picture.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Run {
    /// The sample its piece starts at.
    pub base: i64,
    /// Its first frame's place in its piece, frames (negative: before it).
    pub first: i64,
    /// Percent of recorded speed.
    pub speed_pct: u16,
    /// The file's last sample.
    pub last: usize,
}

impl Run {
    /// Which of `samples`, frames of `frame_ticks`, frame `k` shows.
    pub fn sample(&self, k: u64, samples: &[SampleInfo], frame_ticks: u32) -> usize {
        let place = self.first + k as i64;
        let i = if self.speed_pct == 100 {
            self.base + place
        } else {
            let start = usize::try_from(self.base).ok().and_then(|b| samples.get(b));
            let ticks = (2 * place + 1) * i64::from(frame_ticks) * i64::from(self.speed_pct);
            let moment = start.map_or(0, |s| s.time as i64) + ticks.div_euclid(200);
            samples.partition_point(|s| s.time as i64 <= moment) as i64 - 1
        };
        i.clamp(0, self.last as i64) as usize
    }
}

/// How much of what is mixed in shows at each frame of a run: frame `k`, `from`
/// frames into a transition `of` frames long, shows `(from + k + ½) / of` of it
/// (rising) or the rest (falling).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Ramp {
    /// Frames of the transition before the run's first.
    pub from: u32,
    /// The whole transition, frames.
    pub of: u32,
    /// Rising, or falling.
    pub rising: bool,
}

impl Ramp {
    /// How much shows at frame `k`, 0 to 1.
    pub fn at(&self, k: u64) -> f32 {
        let x = (f64::from(self.from) + k as f64 + 0.5) / f64::from(self.of.max(1));
        let x = x.clamp(0.0, 1.0) as f32;
        if self.rising { x } else { 1.0 - x }
    }
}

/// What a run is mixed with.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Mix {
    /// Another piece's run, crossing it (a dissolve); `None`: black.
    pub with: Option<Run>,
    /// How much of it shows.
    pub ramp: Ramp,
}

/// How a piece meets what is beside it, in frames of its own.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Side {
    Cut,
    Black(u32),
    Dissolve(u32),
}

impl Side {
    fn frames(self) -> u32 {
        match self {
            Side::Cut => 0,
            Side::Black(n) | Side::Dissolve(n) => n,
        }
    }
}

/// A piece as the export lays it: its samples, and the frames it makes.
struct Laid {
    index: usize,
    a: usize,
    b: usize,
    lead: u32,
    kept: u32,
    tail: u32,
}

/// A stretch of a track's sound, in order.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Part {
    /// The source from `from_us` to `to_us` (clip time, µs), played in `out_us`:
    /// the same length as recorded, else faster or slower. In a dissolve
    /// more of the source plays either side, crossing its neighbor's.
    Source {
        /// Start, µs.
        from_us: i64,
        /// End, µs.
        to_us: i64,
        /// How long it plays in the export, µs.
        out_us: i64,
        /// At another speed, the pitch is kept (else it moves with the speed).
        keep_pitch: bool,
        /// More of the source before it, playing this long before its place, µs.
        lead_us: i64,
        /// More after it, playing this long past its place, µs.
        tail_us: i64,
        /// It rises from silence over this long from its first sound, µs.
        fade_in_us: i64,
        /// It falls to silence over this long to its last sound, µs.
        fade_out_us: i64,
    },
    /// Silence this long, µs.
    Silence {
        /// Length, µs.
        us: i64,
    },
}

/// Packets that go into the export as they are.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Packets {
    /// First packet.
    pub from: usize,
    /// Past the last packet.
    pub to: usize,
    /// Where packet `from` starts in the export, µs (negative: before its start,
    /// skipped by the edit list).
    pub start_us: i64,
}

/// One audio track of the export.
#[derive(Clone, Debug, PartialEq)]
pub struct AudioOut {
    /// The source track, by index.
    pub track: usize,
    /// Its gain.
    pub volume: f32,
    /// What it plays.
    pub parts: Vec<Part>,
    /// When its packets can be copied as they are.
    pub copy: Option<Packets>,
    /// Other source tracks mixed into this one, each with its gain (a share's one
    /// track); empty for an export.
    pub also: Vec<(usize, f32)>,
}

/// A title over the export's frames.
#[derive(Clone, Debug, PartialEq)]
pub struct TitleOut {
    /// The edit's title.
    pub title: Title,
    /// Its first frame in the export.
    pub from: u64,
    /// How much of it shows at each of its frames, 0 to 1.
    pub shown: Vec<f32>,
    /// Its words drawn at the export's size, and where their top left falls in
    /// the frame, px: filled in by the shell before the export runs.
    pub picture: Option<(Bgra, (i32, i32))>,
}

impl TitleOut {
    /// How much of it shows at export frame `k`.
    pub fn at(&self, k: u64) -> f32 {
        k.checked_sub(self.from)
            .and_then(|i| self.shown.get(i as usize))
            .copied()
            .unwrap_or(0.0)
    }

    /// Where its words go in a frame of `size`, drawn `drawn` px: centred on its
    /// place, kept inside the frame where they fit.
    pub fn place(&self, size: (u32, u32), drawn: (u32, u32)) -> (i32, i32) {
        let (x, y) = self.title.top_left(
            (f64::from(size.0), f64::from(size.1)),
            (f64::from(drawn.0), f64::from(drawn.1)),
        );
        (x.round() as i32, y.round() as i32)
    }

    /// Its drawing's height for a frame `frame_height` px tall.
    pub fn height(&self, frame_height: u32) -> u32 {
        (self.title.tall() * f64::from(frame_height))
            .round()
            .max(1.0) as u32
    }
}

/// Everything an export will do.
#[derive(Clone, Debug, PartialEq)]
pub struct Plan {
    /// How much is re-encoded.
    pub mode: Mode,
    /// The video, in order.
    pub steps: Vec<Step>,
    /// The export's picture size.
    pub size: (u32, u32),
    /// The part of the picture taken, in source pixels: left, top, width, height.
    pub crop: Option<(u32, u32, u32, u32)>,
    /// Video ticks per second (the source's).
    pub timescale: u32,
    /// One frame, video ticks.
    pub frame_ticks: u32,
    /// Frames in the export.
    pub frames: u64,
    /// Frames re-encoded (black ones too).
    pub encoded: u64,
    /// The audio tracks, in source order.
    pub audio: Vec<AudioOut>,
    /// What re-encoded frames are encoded with.
    pub settings: Settings,
    /// The export's length, µs.
    pub duration_us: u64,
    /// One frame kept of every this many (a lower frame rate); 1 keeps all.
    pub every: u32,
    /// Titles over the frames, in the order they start.
    pub titles: Vec<TitleOut>,
}

/// A full render to settings of its own (a share): every frame re-encoded.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Render {
    /// The video codec.
    pub codec: Codec,
    /// Video bitrate, bit/s.
    pub bitrate: u64,
    /// The picture's size, px: the crop (or the frame) scaled to it.
    pub size: (u32, u32),
    /// One frame kept of every this many.
    pub every: u32,
}

/// Frames a stretch of `frames` keeps, one of every `every`.
pub fn kept(frames: u64, every: u32) -> u64 {
    frames.div_ceil(u64::from(every.max(1)))
}

/// The clip's tracks that only mix others it also holds: each one's
/// index, and the indexes of the tracks it mixes. From the clip's sidecar
/// (`glint_core::sidecar::mixes`).
pub type Mixes = [(usize, Vec<usize>)];

/// Makes each derived mix of an export again from its sources as edited, so a
/// source turned off or down in the editor is off or down in the mix too. The
/// mix keeps its own place, name and role in the export. A mix whose
/// sources are all on at their recorded level is the recorded one, left as it is
/// (and copied when nothing else needs encoding); one whose sources are all off is
/// left out.
pub fn remix(plan: &mut Plan, mixes: &Mixes, edits: &EditList) {
    plan.audio.retain_mut(|out| {
        let Some((_, from)) = mixes.iter().find(|(d, _)| *d == out.track) else {
            return true;
        };
        let recorded = from.iter().all(|j| {
            let e = edits.track(*j);
            e.on && e.volume == 1.0
        });
        if recorded {
            return true;
        }
        out.also = from
            .iter()
            .filter(|j| edits.track(**j).on)
            .map(|j| (*j, edits.track(*j).volume))
            .collect();
        // Its own sound is the recorded mix: only its sources are heard.
        out.volume = 0.0;
        out.copy = None;
        !out.also.is_empty()
    });
}

/// Encodes what `steps` would copy.
fn encode_all(steps: &mut [Step]) {
    for step in steps {
        if let Step::Copy { from, to } = *step {
            // Copies start on a keyframe.
            *step = Step::Encode {
                decode_from: from,
                from,
                to,
            };
        }
    }
}

/// The plan for rendering `edits` to `render`: the export's cuts, gaps and crop,
/// every frame re-encoded at the render's codec, bitrate, size and frame rate, and
/// every track that is on mixed into one (players and chat apps play only the
/// first track). A derived mix (`mixes`) is left out of it: its sources are in it.
pub fn render(
    video: &File,
    audio: &[AudioTrack],
    edits: &EditList,
    mixes: &Mixes,
    render: &Render,
) -> Result<Plan, PlanError> {
    let mut p = plan(video, audio, edits)?;
    p.audio
        .retain(|o| !mixes.iter().any(|(d, _)| *d == o.track));
    let every = render.every.max(1);
    p.mode = Mode::Full;
    encode_all(&mut p.steps);
    p.size = render.size;
    p.every = every;
    p.frames = p.steps.iter().map(|s| kept(s.frames(), every)).sum();
    p.encoded = p.frames;
    let fps = (p.settings.fps as f64 / f64::from(every)).round().max(1.0) as u32;
    p.settings = Settings {
        codec: render.codec,
        rate_control: RateControl::Cbr,
        bitrate: render.bitrate,
        fps,
        // A keyframe a second.
        gop_frames: fps,
        width: render.size.0,
        height: render.size.1,
        ..p.settings
    };
    let mut on = std::mem::take(&mut p.audio).into_iter();
    p.audio = match on.next() {
        Some(mut first) => {
            first.copy = None;
            first.also = on.map(|o| (o.track, o.volume)).collect();
            vec![first]
        }
        None => Vec::new(),
    };
    Ok(p)
}

/// Why nothing can be planned.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum PlanError {
    /// The source has no pictures.
    #[error("the clip has no video")]
    NoVideo,
    /// The edit keeps no frame.
    #[error("the edit keeps nothing")]
    NothingKept,
}

/// The source video's timing, as the plan sees it.
pub(crate) struct Timing<'a> {
    samples: &'a [SampleInfo],
    timescale: i64,
    skip: i64,
    delay_us: i64,
    /// One frame, ticks: the most common sample duration.
    frame_ticks: u32,
    /// One frame, µs.
    frame_us: i64,
}

impl<'a> Timing<'a> {
    /// The timing of `video`'s pictures.
    pub(crate) fn of(video: &'a File) -> Self {
        let track = &video.track;
        let frame_ticks = frame_ticks(&video.samples);
        let mut t = Timing {
            samples: &video.samples,
            timescale: i64::from(track.timescale.max(1)),
            skip: track.skip as i64,
            delay_us: track.delay_ms as i64 * 1000,
            frame_ticks,
            frame_us: 1,
        };
        t.frame_us = t.us(i64::from(frame_ticks)).max(1);
        t
    }
}

impl Timing<'_> {
    /// Ticks to µs, to the nearest.
    fn us(&self, ticks: i64) -> i64 {
        (ticks * US + self.timescale / 2).div_euclid(self.timescale)
    }

    /// When sample `i` starts showing, µs of clip time.
    pub(crate) fn start(&self, i: usize) -> i64 {
        self.us(self.samples[i].time as i64 - self.skip) + self.delay_us
    }

    /// When sample `i` stops showing.
    fn end(&self, i: usize) -> i64 {
        let s = &self.samples[i];
        self.us(s.time as i64 + i64::from(s.duration) - self.skip) + self.delay_us
    }

    /// The frame boundary nearest `t`: how many frames show before it.
    fn boundary(&self, t: i64) -> usize {
        self.samples.partition_point(|s| {
            let start = self.us(s.time as i64 - self.skip) + self.delay_us;
            start + self.us(i64::from(s.duration)) / 2 <= t
        })
    }

    /// The keyframe at or before sample `i`.
    fn keyframe_before(&self, i: usize) -> usize {
        (0..=i).rev().find(|&k| self.samples[k].sync).unwrap_or(0)
    }

    /// The first keyframe after sample `i`, or the end.
    fn keyframe_after(&self, i: usize) -> usize {
        (i + 1..self.samples.len())
            .find(|&k| self.samples[k].sync)
            .unwrap_or(self.samples.len())
    }

    /// Whole frames in `us`, to the nearest; none for less than half of one.
    fn frames_in(&self, us: i64) -> u32 {
        ((us + self.frame_us / 2) / self.frame_us).max(0) as u32
    }

    /// The length of `frames` frames, µs.
    fn us_of(&self, frames: u32) -> i64 {
        self.us(i64::from(frames) * i64::from(self.frame_ticks))
    }
}

/// The most common sample duration: one frame.
pub(crate) fn frame_ticks(samples: &[SampleInfo]) -> u32 {
    let mut durations: Vec<u32> = samples.iter().map(|s| s.duration).collect();
    durations.sort_unstable();
    let mut best = (0, 0);
    let mut run = (0, 0);
    for d in durations {
        run = if d == run.0 { (d, run.1 + 1) } else { (d, 1) };
        if run.1 > best.1 {
            best = run;
        }
    }
    best.0.max(1)
}

/// Plans exporting `edits` from `video` (the clip, or its webcam file) with the
/// clip's `audio` tracks.
pub fn plan(video: &File, audio: &[AudioTrack], edits: &EditList) -> Result<Plan, PlanError> {
    if video.samples.is_empty() {
        return Err(PlanError::NoVideo);
    }
    let track = &video.track;
    let t = Timing::of(video);
    // An edit the editor made is tidy already and ends within the clip. One from
    // elsewhere (a damaged file, a request over the pipe) is tidied here to twice
    // the clip and a second more, so no time in it asks for years of black or
    // overflows what follows.
    let reach = u64::try_from(t.end(video.samples.len() - 1)).unwrap_or(0);
    let mut tidied = edits.clone();
    tidied.tidy_to(Some(reach.saturating_mul(2).saturating_add(1_000_000)));
    let edits = &tidied;
    let cut = edits.cut((track.width, track.height));
    let crop = cut.map(|(part, _)| part);
    let laid = lay(edits, &t);
    let sides = sides(edits, &t, &laid);
    let pieces = Pieces {
        edits,
        t: &t,
        laid: &laid,
        sides: &sides,
    };
    let mut out = Laying::default();
    for j in 0..laid.len() {
        pieces.lay(j, crop.is_some(), &mut out);
    }
    let Laying {
        steps,
        parts,
        video_us,
    } = out;
    if steps.is_empty() {
        return Err(PlanError::NothingKept);
    }
    // Titles: the frames each covers, re-encoded to carry it.
    let titles = titles(edits, &t, &steps);
    let covered: Vec<(u64, u64)> = titles
        .iter()
        .map(|t| (t.from, t.from + t.shown.len() as u64))
        .collect();
    let mut steps = cover(steps, &covered, &t);
    let copied = |s: &Step| matches!(s, Step::Copy { .. });
    // AV1 encoded here and the clip's own cannot share one track: a player reads the
    // whole of it by the first keyframe's sequence header.
    if track.codec == Codec::Av1 && !steps.iter().all(copied) {
        encode_all(&mut steps);
    }
    let encoded: u64 = steps.iter().filter(|s| !copied(s)).map(Step::frames).sum();
    let copies = steps.iter().any(copied);
    let mode = if crop.is_some() || !copies {
        Mode::Full
    } else if encoded > 0 {
        Mode::Smart
    } else {
        Mode::Passthrough
    };
    let audio_out = audio_out(audio, edits, &parts);
    let size = cut.map_or((track.width, track.height), |(_, size)| size);
    let settings = settings(video, size, t.frame_ticks, track.codec);
    Ok(Plan {
        mode,
        frames: steps.iter().map(Step::frames).sum(),
        steps,
        size,
        crop,
        timescale: track.timescale,
        frame_ticks: t.frame_ticks,
        encoded,
        audio: audio_out,
        settings,
        duration_us: video_us.max(0) as u64,
        every: 1,
        titles,
    })
}

/// Each piece as it plays: its samples, and the frames it makes. A piece that
/// keeps no frame is left out.
fn lay(edits: &EditList, t: &Timing<'_>) -> Vec<Laid> {
    let samples = t.samples;
    edits
        .pieces
        .iter()
        .enumerate()
        .filter_map(|(index, piece)| {
            let (from, to) = (piece.from_us as i64, piece.to_us as i64);
            let a = t.boundary(from);
            let b = t.boundary(to).max(a);
            if b == a {
                return None;
            }
            // Where the picture file has no frames (a webcam file starts late or
            // ends early), black, as long as it plays.
            let pct = piece.speed() as i64;
            let played = |us: i64| (us * 100 + pct / 2) / pct;
            let lead = t.frames_in(played(t.start(a) - from));
            let tail = if b == samples.len() {
                t.frames_in(played(to - t.end(b - 1)))
            } else {
                0
            };
            let kept = if piece.is_recorded_speed() {
                (b - a) as u32
            } else {
                t.frames_in(played(t.end(b - 1) - t.start(a))).max(1)
            };
            Some(Laid {
                index,
                a,
                b,
                lead,
                kept,
                tail,
            })
        })
        .collect()
}

/// How each laid piece meets its neighbors, in its own frames, at most
/// half of them. A dissolve needs the piece beside it laid next to it with
/// pictures at the cut (no black from a short webcam file between); otherwise it
/// dips.
fn sides(edits: &EditList, t: &Timing<'_>, laid: &[Laid]) -> Vec<(Side, Side)> {
    laid.iter()
        .enumerate()
        .map(|(j, l)| {
            let (into, out) = edits.meets(l.index);
            let side = |meet: Meet, crossed: bool| {
                let n = t.frames_in(meet.inside() as i64).min(l.kept / 2);
                match meet {
                    _ if n == 0 => Side::Cut,
                    Meet::Cut => Side::Cut,
                    Meet::Dissolve(_) if crossed => Side::Dissolve(n),
                    Meet::Black(_) | Meet::Dissolve(_) => Side::Black(n),
                }
            };
            let before = j
                .checked_sub(1)
                .is_some_and(|p| laid[p].index + 1 == l.index && laid[p].tail == 0);
            let after = laid
                .get(j + 1)
                .is_some_and(|n| n.index == l.index + 1 && n.lead == 0);
            (
                side(into, before && l.lead == 0),
                side(out, after && l.tail == 0),
            )
        })
        .collect()
}

/// The export's steps and sound so far, as the pieces are laid one after another.
#[derive(Default)]
struct Laying {
    steps: Vec<Step>,
    parts: Vec<Part>,
    /// The export's length so far, µs.
    video_us: i64,
}

/// What laying a piece reads: the edit, the clip's timing, every piece as laid
/// and how each meets its neighbors.
struct Pieces<'a> {
    edits: &'a EditList,
    t: &'a Timing<'a>,
    laid: &'a [Laid],
    sides: &'a [(Side, Side)],
}

impl Pieces<'_> {
    /// The run of `l`'s pictures whose first frame is its frame `first`.
    fn run_of(&self, l: &Laid, first: i64) -> Run {
        Run {
            base: l.a as i64,
            first,
            speed_pct: self.edits.pieces[l.index].speed() as u16,
            last: self.t.samples.len() - 1,
        }
    }

    /// `frames` frames of `l` from its frame `first`, mixed with `with` (black
    /// when `None`) as `ramp` says.
    fn mixed(&self, l: &Laid, first: i64, frames: u32, with: Option<Run>, ramp: Ramp) -> Step {
        Step::Run {
            run: self.run_of(l, first),
            frames,
            mix: Some(Mix { with, ramp }),
        }
    }

    /// Lays piece `j`: the black of its gap and lead, its way in, its middle, its
    /// way out, the black of its tail, and its sound.
    fn lay(&self, j: usize, cropped: bool, out: &mut Laying) {
        let (t, l) = (self.t, &self.laid[j]);
        let piece = &self.edits.pieces[l.index];
        // A gap, unless nothing has been kept yet.
        let gap = t.frames_in(piece.gap_us as i64);
        if gap > 0 && !out.steps.is_empty() {
            out.steps.push(Step::Black { frames: gap });
            out.parts.push(Part::Silence {
                us: i64::from(gap) * t.frame_us,
            });
            out.video_us += i64::from(gap) * t.frame_us;
        }
        if l.lead > 0 {
            out.steps.push(Step::Black { frames: l.lead });
        }
        let (lead_us, fade_in_us) = self.way_in(j, &mut out.steps);
        self.middle(j, cropped, &mut out.steps);
        let (tail_us, fade_out_us) = self.way_out(j, &mut out.steps);
        if l.tail > 0 {
            out.steps.push(Step::Black { frames: l.tail });
        }
        // The black either side stands for source time at the piece's speed.
        let pct = i64::from(piece.speed() as u16);
        let source_us = |frames: u32| i64::from(frames) * t.frame_us * pct / 100;
        let start = t.start(l.a) - source_us(l.lead);
        let end = t.end(l.b - 1) + source_us(l.tail);
        let out_us = if piece.is_recorded_speed() {
            end - start
        } else {
            // From ticks, so long pieces do not drift from the picture.
            t.us_of(l.lead + l.kept + l.tail)
        };
        out.parts.push(Part::Source {
            from_us: start,
            to_us: end,
            out_us,
            keep_pitch: piece.keep_pitch,
            lead_us,
            tail_us,
            fade_in_us,
            fade_out_us,
        });
        out.video_us += out_us;
    }

    /// Piece `j`'s way in: from black, or crossing more of the piece before. How
    /// long more of the source sounds before it, and how long it fades in, µs.
    fn way_in(&self, j: usize, steps: &mut Vec<Step>) -> (i64, i64) {
        let (t, l) = (self.t, &self.laid[j]);
        match self.sides[j].0 {
            Side::Cut => (0, 0),
            Side::Black(n) => {
                let ramp = Ramp {
                    from: 0,
                    of: n,
                    rising: false,
                };
                steps.push(self.mixed(l, 0, n, None, ramp));
                (0, t.us_of(n))
            }
            Side::Dissolve(n) => {
                let p = &self.laid[j - 1];
                let before = self.sides[j - 1].1.frames();
                let ramp = Ramp {
                    from: before,
                    of: before + n,
                    rising: false,
                };
                let with = self.run_of(p, i64::from(p.kept));
                steps.push(self.mixed(l, 0, n, Some(with), ramp));
                (t.us_of(before), t.us_of(before + n))
            }
        }
    }

    /// Piece `j`'s middle, between its ways in and out: copied from a keyframe on,
    /// re-encoded up to one, or re-encoded whole when it is cropped or plays at
    /// another speed.
    fn middle(&self, j: usize, cropped: bool, steps: &mut Vec<Step>) {
        let (t, l) = (self.t, &self.laid[j]);
        let (into, out) = self.sides[j];
        let (n_in, n_out) = (into.frames(), out.frames());
        let middle = l.kept - n_in - n_out;
        if middle == 0 {
            return;
        }
        if !self.edits.pieces[l.index].is_recorded_speed() {
            steps.push(Step::Run {
                run: self.run_of(l, i64::from(n_in)),
                frames: middle,
                mix: None,
            });
            return;
        }
        // At its recorded speed a piece keeps a frame for each of its source's, so
        // its sides lie inside it; at another a slowed piece keeps more frames than
        // its source has.
        let (a, b) = (l.a + n_in as usize, l.b - n_out as usize);
        if cropped {
            steps.push(Step::Encode {
                decode_from: t.keyframe_before(a),
                from: a,
                to: b,
            });
        } else if t.samples[a].sync {
            steps.push(Step::Copy { from: a, to: b });
        } else {
            let next = t.keyframe_after(a);
            steps.push(Step::Encode {
                decode_from: t.keyframe_before(a),
                from: a,
                to: next.min(b),
            });
            if next < b {
                steps.push(Step::Copy { from: next, to: b });
            }
        }
    }

    /// Piece `j`'s way out: to black, or crossing what leads into the piece after.
    /// How long more of the source sounds past it, and how long it fades out, µs.
    fn way_out(&self, j: usize, steps: &mut Vec<Step>) -> (i64, i64) {
        let (t, l) = (self.t, &self.laid[j]);
        match self.sides[j].1 {
            Side::Cut => (0, 0),
            Side::Black(n) => {
                let ramp = Ramp {
                    from: 0,
                    of: n,
                    rising: true,
                };
                steps.push(self.mixed(l, i64::from(l.kept - n), n, None, ramp));
                (0, t.us_of(n))
            }
            Side::Dissolve(n) => {
                let q = &self.laid[j + 1];
                let after = self.sides[j + 1].0.frames();
                let ramp = Ramp {
                    from: 0,
                    of: n + after,
                    rising: true,
                };
                let with = self.run_of(q, -i64::from(n));
                steps.push(self.mixed(l, i64::from(l.kept - n), n, Some(with), ramp));
                (t.us_of(after), t.us_of(n + after))
            }
        }
    }
}

/// When each frame of `steps` starts in the export, and when the last one ends, µs.
fn frame_starts(steps: &[Step], t: &Timing<'_>) -> Vec<i64> {
    let mut ticks = 0i64;
    let mut out = vec![0];
    for step in steps {
        for length in step.lengths(t.samples, t.frame_ticks) {
            ticks += i64::from(length);
            out.push(t.us(ticks));
        }
    }
    out
}

/// The titles with words over the frames `steps` make: the frames each covers and how
/// much of it shows at each, both by when the frames show.
fn titles(edits: &EditList, t: &Timing<'_>, steps: &[Step]) -> Vec<TitleOut> {
    let mut words = edits
        .titles
        .iter()
        .filter(|title| !title.words.trim().is_empty())
        .peekable();
    if words.peek().is_none() {
        return Vec::new();
    }
    let starts = frame_starts(steps, t);
    let frames: Vec<(i64, i64)> = starts.windows(2).map(|w| (w[0], w[1])).collect();
    let middle = |(start, end): (i64, i64)| start.midpoint(end);
    // The boundary nearest a time: how many frames are past their middle there.
    let boundary = |us: u64| {
        let us = i64::try_from(us).unwrap_or(i64::MAX);
        frames.partition_point(|f| middle(*f) <= us)
    };
    words
        .filter_map(|title| {
            let (from, to) = (boundary(title.from_us), boundary(title.to_us));
            (to > from).then(|| TitleOut {
                title: title.clone(),
                from: from as u64,
                shown: frames[from..to]
                    .iter()
                    .map(|f| title.shown(middle(*f).max(0) as u64))
                    .collect(),
                picture: None,
            })
        })
        .collect()
}

/// Each audio track that is on, playing `parts`; its packets copied as they are
/// when one stretch of it plays as recorded, unfaded, at its recorded level.
fn audio_out(audio: &[AudioTrack], edits: &EditList, parts: &[Part]) -> Vec<AudioOut> {
    let single = parts.len() == 1;
    audio
        .iter()
        .enumerate()
        .filter(|(i, _)| edits.track(*i).on)
        .map(|(i, source)| {
            let volume = edits.track(i).volume;
            let copy = match (single, parts.first()) {
                (
                    true,
                    Some(&Part::Source {
                        from_us,
                        to_us,
                        out_us,
                        fade_in_us: 0,
                        fade_out_us: 0,
                        ..
                    }),
                ) if volume == 1.0 && out_us == to_us - from_us => {
                    copy_packets(source, from_us, to_us)
                }
                _ => None,
            };
            AudioOut {
                track: i,
                volume,
                parts: parts.to_vec(),
                copy,
                also: Vec::new(),
            }
        })
        .collect()
}

/// `steps` with the frames in `windows` (export frames, start and end) no longer
/// copied: each copied stretch is re-encoded where a window covers it, and after
/// one up to the next keyframe, where copying can start again.
fn cover(steps: Vec<Step>, windows: &[(u64, u64)], t: &Timing) -> Vec<Step> {
    if windows.is_empty() {
        return steps;
    }
    let covered = |k: u64| windows.iter().any(|(a, b)| (*a..*b).contains(&k));
    let mut out = Vec::new();
    let mut at = 0u64;
    for step in steps {
        let frames = step.frames();
        let Step::Copy { from, to } = step else {
            out.push(step);
            at += frames;
            continue;
        };
        let k = |i: usize| at + (i - from) as u64;
        let mut i = from;
        while i < to {
            let mut j = i + 1;
            // Copying runs while nothing is covered, and starts only on a
            // keyframe; the rest is encoded until it can.
            if !covered(k(i)) && t.samples[i].sync {
                while j < to && !covered(k(j)) {
                    j += 1;
                }
                out.push(Step::Copy { from: i, to: j });
            } else {
                while j < to && (covered(k(j)) || !t.samples[j].sync) {
                    j += 1;
                }
                out.push(Step::Encode {
                    decode_from: t.keyframe_before(i),
                    from: i,
                    to: j,
                });
            }
            i = j;
        }
        at += frames;
    }
    out
}

/// The packets of `track` that cover clip time `from_us..to_us`, one early for the
/// overlap AAC carries between packets.
fn copy_packets(track: &AudioTrack, from_us: i64, to_us: i64) -> Option<Packets> {
    let rate = i64::from(track.timescale.max(1));
    let skip = track.skip as i64;
    let delay = track.delay_ms as i64 * 1000;
    let start = |s: &SampleInfo| (s.time as i64 - skip) * US / rate + delay;
    let samples = &track.samples;
    let covering = samples.partition_point(|s| start(s) <= from_us);
    let first = covering.saturating_sub(2);
    let last = samples.partition_point(|s| start(s) < to_us);
    (first < last).then(|| Packets {
        from: first,
        to: last,
        start_us: start(&samples[first]) - from_us,
    })
}

/// Settings for re-encoding: the source's codec, frame rate and keyframe
/// interval, and its bitrate scaled to the picture kept.
fn settings(video: &File, size: (u32, u32), frame_ticks: u32, codec: Codec) -> Settings {
    let track = &video.track;
    let samples = &video.samples;
    let fps = ((f64::from(track.timescale) / f64::from(frame_ticks)).round() as u32).max(1);
    let keys: Vec<usize> = (0..samples.len()).filter(|&i| samples[i].sync).collect();
    let gop = keys
        .windows(2)
        .map(|w| (w[1] - w[0]) as u32)
        .max()
        .unwrap_or(fps)
        .max(1);
    let bytes: u64 = samples.iter().map(|s| u64::from(s.size)).sum();
    let ticks: u64 = samples.iter().map(|s| u64::from(s.duration)).sum();
    let seconds = ticks as f64 / f64::from(track.timescale.max(1));
    let full = f64::from(track.width.max(1)) * f64::from(track.height.max(1));
    let kept = f64::from(size.0) * f64::from(size.1);
    let bitrate = if seconds > 0.0 {
        (bytes as f64 * 8.0 / seconds * (kept / full)) as u64
    } else {
        0
    };
    let bitrate = bitrate.max(MIN_BITRATE);
    // An export is encoded as Glint always encoded: CBR at the clip's own rate.
    Settings {
        codec,
        rate_control: RateControl::Cbr,
        bitrate,
        peak: bitrate,
        depth: None,
        // The clip's own color, so frames re-encoded beside copied ones match them.
        color: glint_core::media::Color::from_codes(track.color),
        qp: 23,
        fps,
        gop_frames: gop,
        width: size.0,
        height: size.1,
    }
}

/// The export's waveform peaks, taken from the clip's own (nothing decoded): each
/// part's buckets, silence for gaps, scaled by volume.
pub fn peaks(source: &Peaks, plan: &Plan) -> Peaks {
    let rate = i64::from(source.rate.max(1));
    let bucket = i64::from(source.bucket_frames.max(1));
    let to_bucket = |us: i64| (us * rate / US).div_euclid(bucket);
    let tracks = plan
        .audio
        .iter()
        .filter_map(|out| {
            let (role, peaks) = source.tracks.get(out.track)?;
            let mut list = Vec::new();
            for part in &out.parts {
                match *part {
                    Part::Source {
                        from_us,
                        to_us,
                        out_us,
                        ..
                    } => {
                        // Each bucket out reads the source's at its moment.
                        let (first, last) = (to_bucket(from_us), to_bucket(to_us));
                        let n = (to_bucket(from_us + out_us) - first).max(0);
                        for j in 0..n {
                            let b = first + (last - first) * j / n.max(1);
                            let p = usize::try_from(b).ok().and_then(|b| peaks.get(b)).copied();
                            let scaled = f32::from(p.unwrap_or(0)) * out.volume;
                            list.push(scaled.min(32_767.0) as u16);
                        }
                    }
                    Part::Silence { us } => {
                        list.extend(std::iter::repeat_n(0, to_bucket(us).max(0) as usize));
                    }
                }
            }
            Some((*role, list))
        })
        .collect();
    Peaks {
        bucket_frames: source.bucket_frames,
        rate: source.rate,
        tracks,
    }
}
