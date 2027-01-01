//! The edit list: how one clip is cut, mixed and cropped
//! for export, kept beside it as `<stem>.edit.json`. The clip is never touched: an
//! edit list only says what to take from it.
//!
//! Version history:
//! - v1: pieces, tracks, crop, webcam, markers.
//! - v5: the picture stretched without its black bars, off.
//!
//! - **Times** are microseconds. Source times count from the clip's first frame;
//!   timeline times from the start of the edit. Cuts fall on frame boundaries
//!   ([`Grid`]).
//! - **Pieces** play in order. Each takes a range of the source and may follow a
//!   gap (black and silence) that a lift left. The first piece never has one, and
//!   nothing trails the last.
//! - **History** ([`History`]) keeps every state the editor passed through, so
//!   undo and redo restore them exactly.

use serde::{Deserialize, Serialize};

use crate::schema::{Format, Migration, Schema, adds_only};

/// One million: microseconds per second.
const US: u64 = 1_000_000;

/// The edit list's file name for a clip with this stem.
pub fn file_name(stem: &str) -> String {
    format!("{stem}.edit.json")
}

/// How one clip is edited.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct EditList {
    /// The video it edits: its file name, without folders.
    pub source: String,
    /// What plays, in order.
    pub pieces: Vec<Piece>,
    /// Each audio track, in file order.
    pub tracks: Vec<TrackEdit>,
    /// The crop: timed rectangles, one entry today; none for no crop. Of the
    /// stretched picture, where it is.
    pub crop: Vec<CropKey>,
    /// The picture stretched, without its black bars. One entry; none shows it as
    /// recorded.
    pub stretch: Vec<Stretch>,
    /// Take the picture from the separate webcam file instead.
    pub webcam: bool,
    /// Markers added in the editor, source µs, sorted. The marker hotkey's stay in
    /// the sidecar.
    pub markers: Vec<u64>,
    /// Words over the picture, in the order they start.
    pub titles: Vec<Title>,
}

/// Words over the picture for a stretch of the timeline. They stay at
/// their timeline times whatever the pieces under them do, as a title on a track
/// of its own does.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Title {
    /// The words; each line break starts a line.
    pub words: String,
    /// Where it starts showing, timeline µs.
    pub from_us: u64,
    /// Where it stops (exclusive).
    pub to_us: u64,
    /// Its middle across the frame, in frame widths from the left.
    pub x: f64,
    /// Its middle down the frame, in frame heights from the top.
    pub y: f64,
    /// Its letters' height, in frame heights.
    pub size: f64,
}

impl Default for Title {
    fn default() -> Self {
        Self {
            words: String::new(),
            from_us: 0,
            to_us: 0,
            x: 0.5,
            y: TITLE_Y,
            size: TITLE_SIZES[1],
        }
    }
}

/// Where a new title sits, in frame heights from the top: the lower third.
pub const TITLE_Y: f64 = 0.82;

/// The letter heights a title steps through, in frame heights.
pub const TITLE_SIZES: [f64; 5] = [0.045, 0.06, 0.08, 0.11, 0.15];

/// How long a new title shows, µs.
pub const TITLE_US: u64 = 3_000_000;

/// A title fades in and out over this long, µs (at most a third of it).
pub const TITLE_FADE_US: u64 = 200_000;

impl Title {
    /// How much of it shows at timeline `t`, 0 to 1: fading in from its start and
    /// out to its end.
    pub fn shown(&self, t: u64) -> f32 {
        if t < self.from_us || t >= self.to_us {
            return 0.0;
        }
        let fade = TITLE_FADE_US.min((self.to_us - self.from_us) / 3).max(1);
        let rise = (t - self.from_us) as f64 / fade as f64;
        let fall = (self.to_us - t) as f64 / fade as f64;
        rise.min(fall).min(1.0) as f32
    }

    /// Its words' height, in frame heights: its size for each line.
    pub fn tall(&self) -> f64 {
        self.size * self.words.split('\n').count().max(1) as f64
    }

    /// Where its words' top left goes, drawn `drawn` big in a frame `frame` big
    /// (in any one unit): centred on its place, kept inside the frame where they
    /// fit, else centred on it.
    pub fn top_left(&self, frame: (f64, f64), drawn: (f64, f64)) -> (f64, f64) {
        let at = |middle: f64, frame: f64, drawn: f64| {
            let room = frame - drawn;
            if room >= 0.0 {
                (middle * frame - drawn / 2.0).clamp(0.0, room)
            } else {
                room / 2.0
            }
        };
        (at(self.x, frame.0, drawn.0), at(self.y, frame.1, drawn.1))
    }

    /// The next of [`TITLE_SIZES`] after its size (`bigger`) or before it, stopping
    /// at the ends.
    pub fn step_size(&self, bigger: bool) -> f64 {
        // A hair of tolerance: a size written as one of them is that one.
        let eps = if bigger { 1e-9 } else { -1e-9 };
        step_through(&TITLE_SIZES, self.size + eps, bigger)
    }
}

/// A range of the source, after a gap.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Piece {
    /// Black and silence before it, timeline µs.
    pub gap_us: u64,
    /// Where it starts in the source, µs.
    pub from_us: u64,
    /// Where it ends in the source, µs (exclusive).
    pub to_us: u64,
    /// How fast it plays, percent of recorded speed: [`SPEED_MIN`] to [`SPEED_MAX`].
    /// 200 plays it in half the time.
    pub speed_pct: u16,
    /// At a speed other than 100, its sound keeps its pitch (stretched in time);
    /// otherwise the pitch moves with the speed, as tape's does.
    pub keep_pitch: bool,
    /// How it comes in: from the piece before it, or from black when
    /// black is before it.
    pub into: Transition,
    /// How it goes out to black, when black follows it. Where a piece
    /// follows it directly, that piece's `into` says how they meet.
    pub out: Transition,
}

impl Default for Piece {
    fn default() -> Self {
        Self {
            gap_us: 0,
            from_us: 0,
            to_us: 0,
            speed_pct: 100,
            keep_pitch: true,
            into: Transition::default(),
            out: Transition::default(),
        }
    }
}

/// How one piece gives way to the next.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Blend {
    /// Straight from one to the next.
    #[default]
    Cut,
    /// The pictures and the sounds cross, centered on the cut.
    Dissolve,
    /// Out to black and in again; beside black, a fade.
    Dip,
}

/// A piece's way in or out.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Transition {
    /// What it does.
    pub blend: Blend,
    /// How long all of it takes, timeline µs (a dissolve or a dip half each side
    /// of the cut; a fade inside the piece).
    pub us: u64,
}

impl Default for Transition {
    fn default() -> Self {
        Self {
            blend: Blend::Cut,
            us: TRANSITION_US,
        }
    }
}

/// A transition's length when first chosen, µs.
pub const TRANSITION_US: u64 = 500_000;

/// The lengths a transition steps through, µs, shortest first.
pub const TRANSITION_LENGTHS: [u64; 5] = [250_000, 500_000, 1_000_000, 1_500_000, 2_000_000];

/// The next of [`TRANSITION_LENGTHS`] after `us` (`longer`) or before it,
/// stopping at the ends.
pub fn step_length(us: u64, longer: bool) -> u64 {
    step_through(&TRANSITION_LENGTHS, us, longer)
}

/// The first of `sorted` (ascending) past `x` going `up`, or the last before it
/// going down; the end it reaches when there is none.
fn step_through<T: Copy + PartialOrd>(sorted: &[T], x: T, up: bool) -> T {
    let (first, last) = (sorted[0], sorted[sorted.len() - 1]);
    if up {
        sorted.iter().copied().find(|s| *s > x).unwrap_or(last)
    } else {
        sorted
            .iter()
            .rev()
            .copied()
            .find(|s| *s < x)
            .unwrap_or(first)
    }
}

/// How a piece meets what is beside it, as it plays.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Meet {
    /// Straight.
    Cut,
    /// From (or to) black over this long inside it, timeline µs.
    Black(u64),
    /// Crossing its neighbor this long either side of the cut, timeline µs: past
    /// its own end (or before its start), more of the source plays.
    Dissolve(u64),
}

impl Meet {
    /// Timeline µs of the piece it takes.
    pub fn inside(self) -> u64 {
        match self {
            Meet::Cut => 0,
            Meet::Black(us) | Meet::Dissolve(us) => us,
        }
    }
}

/// What shows at a timeline moment besides the piece playing there.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Look {
    /// How far toward black, 0 to 1.
    pub black: f32,
    /// Another piece crossing it.
    pub with: Option<With>,
}

/// A piece crossing the one playing, in a dissolve.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct With {
    /// Which piece.
    pub index: usize,
    /// Where in the source, µs (past either end of the piece; not past the
    /// clip's start, and the caller keeps it within the clip's end).
    pub source_us: u64,
    /// How much of it shows, 0 to 1.
    pub weight: f32,
}

/// The slowest a piece plays, percent.
pub const SPEED_MIN: u16 = 25;

/// The fastest a piece plays, percent.
pub const SPEED_MAX: u16 = 400;

/// The speeds a piece steps through, percent, slowest first.
pub const SPEEDS: [u16; 9] = [25, 50, 75, 100, 125, 150, 200, 300, 400];

/// The next of [`SPEEDS`] after `pct` (`faster`) or before it, stopping at the ends.
pub fn step_speed(pct: u16, faster: bool) -> u16 {
    step_through(&SPEEDS, pct, faster)
}

impl Piece {
    /// Its length in the source, µs.
    pub fn len(&self) -> u64 {
        self.to_us.saturating_sub(self.from_us)
    }

    /// Its speed, percent; a value outside the range plays as recorded.
    pub fn speed(&self) -> u64 {
        let pct = self.speed_pct;
        u64::from(if (SPEED_MIN..=SPEED_MAX).contains(&pct) {
            pct
        } else {
            100
        })
    }

    /// Whether it plays at recorded speed.
    pub fn is_recorded_speed(&self) -> bool {
        self.speed() == 100
    }

    /// Timeline µs that `source` µs of it take at its speed, to the nearest.
    pub fn timeline_len(&self, source: u64) -> u64 {
        let pct = self.speed();
        (source * 100 + pct / 2) / pct
    }

    /// Source µs that `timeline` µs of it play, to the nearest.
    pub fn source_len(&self, timeline: u64) -> u64 {
        (timeline * self.speed() + 50) / 100
    }

    /// Its length on the timeline, µs.
    pub fn span_len(&self) -> u64 {
        self.timeline_len(self.len())
    }

    /// Nothing in it.
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
}

/// One audio track's part in the export.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct TrackEdit {
    /// In the export at all.
    pub on: bool,
    /// Gain, 0 to [`VOLUME_MAX`].
    pub volume: f32,
}

impl Default for TrackEdit {
    fn default() -> Self {
        Self {
            on: true,
            volume: 1.0,
        }
    }
}

/// The loudest a track can be set: twice as loud as recorded.
pub const VOLUME_MAX: f32 = 2.0;

/// A crop rectangle from a moment on, in fractions of the frame (so it fits the
/// webcam file too).
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct CropKey {
    /// From this source time, µs.
    pub at_us: u64,
    /// Left edge, 0 to 1.
    pub x: f64,
    /// Top edge, 0 to 1.
    pub y: f64,
    /// Width, 0 to 1.
    pub w: f64,
    /// Height, 0 to 1.
    pub h: f64,
}

/// Crop shapes offered.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Aspect {
    /// 16:9.
    Wide,
    /// 9:16.
    Tall,
    /// 1:1.
    Square,
}

impl Aspect {
    /// Every shape, in the order offered.
    pub const ALL: [Aspect; 3] = [Aspect::Wide, Aspect::Tall, Aspect::Square];

    /// Width over height.
    pub fn ratio(self) -> f64 {
        match self {
            Aspect::Wide => 16.0 / 9.0,
            Aspect::Tall => 9.0 / 16.0,
            Aspect::Square => 1.0,
        }
    }

    /// The shape `key` has on a `frame`, if it is one of these.
    pub fn of(key: &CropKey, frame: (u32, u32)) -> Option<Aspect> {
        let (fw, fh) = (f64::from(frame.0.max(1)), f64::from(frame.1.max(1)));
        let ratio = key.w * fw / (key.h * fh).max(f64::MIN_POSITIVE);
        Aspect::ALL
            .into_iter()
            .find(|a| (a.ratio() / ratio - 1.0).abs() < 0.02)
    }
}

/// A picture this much narrower or wider than a shape still has it.
const NEAR: f64 = 0.01;

/// The narrowest picture that is stretched, width over height: square, less what the
/// bars beside it are measured over.
const NARROWEST: f64 = 0.95;

/// The most of a side one black bar takes; more, and the clip is dark.
const MOST_BAR: f64 = 0.375;

/// The longest shape: this many times its other side.
const LONGEST: u32 = 10;

/// The longest side a picture is stretched to, pixels.
// shortcut: what every graphics card's H.264 encoder takes; raise it for a clip in HEVC
// or AV1 if sizes past it are asked for.
const SIDE_MAX_PX: u32 = 4096;

/// Smallest crop side, pixels: the encoders need at least this.
pub const CROP_MIN_PX: u32 = 64;

impl CropKey {
    /// The whole frame.
    pub const WHOLE: Self = Self {
        at_us: 0,
        x: 0.0,
        y: 0.0,
        w: 1.0,
        h: 1.0,
    };

    /// The largest `aspect` rectangle on a `frame`, scaled by `zoom` (1 is the
    /// largest; more is closer), centred on `center` (fractions) but kept inside.
    pub fn framed(aspect: Aspect, frame: (u32, u32), zoom: f64, center: (f64, f64)) -> Self {
        let (fw, fh) = (f64::from(frame.0.max(1)), f64::from(frame.1.max(1)));
        let ratio = aspect.ratio();
        // The largest such rectangle, in pixels.
        let (mut w, mut h) = if fw / fh > ratio {
            (fh * ratio, fh)
        } else {
            (fw, fw / ratio)
        };
        let most = (w / f64::from(CROP_MIN_PX))
            .min(h / f64::from(CROP_MIN_PX))
            .max(1.0);
        let zoom = zoom.clamp(1.0, most);
        w /= zoom;
        h /= zoom;
        let (w, h) = (w / fw, h / fh);
        Self {
            at_us: 0,
            x: (center.0 - w / 2.0).clamp(0.0, 1.0 - w),
            y: (center.1 - h / 2.0).clamp(0.0, 1.0 - h),
            w,
            h,
        }
    }

    /// How much closer than the largest rectangle of its shape this one is.
    pub fn zoom(&self, frame: (u32, u32)) -> f64 {
        let (fw, fh) = (f64::from(frame.0.max(1)), f64::from(frame.1.max(1)));
        let ratio = self.w * fw / (self.h * fh).max(f64::MIN_POSITIVE);
        let largest_w = if fw / fh > ratio { fh * ratio } else { fw };
        (largest_w / (self.w * fw).max(f64::MIN_POSITIVE)).max(1.0)
    }

    /// Its centre, in fractions.
    pub fn center(&self) -> (f64, f64) {
        (self.x + self.w / 2.0, self.y + self.h / 2.0)
    }

    /// In pixels of a `frame`: left, top, width, height, all even (4:2:0 needs
    /// it), inside the frame and at least [`CROP_MIN_PX`] a side where the frame
    /// allows.
    pub fn pixels(&self, frame: (u32, u32)) -> (u32, u32, u32, u32) {
        // A share far out of the picture (a damaged file) stops at the largest.
        let even = |v: f64| ((v / 2.0).round() as u32).saturating_mul(2);
        let (fw, fh) = (frame.0 & !1, frame.1 & !1);
        let w = even(self.w * f64::from(frame.0)).clamp(CROP_MIN_PX.min(fw), fw);
        let h = even(self.h * f64::from(frame.1)).clamp(CROP_MIN_PX.min(fh), fh);
        let x = even(self.x * f64::from(frame.0)).min(fw - w);
        let y = even(self.y * f64::from(frame.1)).min(fh - h);
        (x, y, w, h)
    }
}

/// What a clip's picture is stretched to.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Fill {
    /// A shape, its width to its height: no side of the picture is made smaller.
    Shape(u32, u32),
    /// A size, pixels.
    Size(u32, u32),
}

impl Default for Fill {
    fn default() -> Self {
        Self::WIDE
    }
}

impl Fill {
    /// 16:9.
    pub const WIDE: Self = Self::Shape(16, 9);

    /// A shape (`21:9`, `2.35:1`) or a size (`1920x1080`) as typed; `None` for anything
    /// else, and for one no picture can have. Two whole numbers that could be a size
    /// are one, unless a colon is between them.
    pub fn parse(text: &str) -> Option<Self> {
        let between = |c: char| c.is_whitespace() || ":/x*×,".contains(c);
        let text = text.trim().to_lowercase();
        let mut sides = text.split(between).filter(|s| !s.is_empty());
        let (w, h) = (sides.next()?, sides.next()?);
        if sides.next().is_some() {
            return None;
        }
        let whole = (w.parse::<u32>(), h.parse::<u32>());
        let to = match whole {
            (Ok(w), Ok(h)) if w.min(h) >= CROP_MIN_PX && !text.contains(':') => {
                Self::Size(w & !1, h & !1)
            }
            (Ok(w), Ok(h)) => Self::Shape(w, h),
            _ => {
                let hundredths = |s: &str| {
                    let v: f64 = s.parse().ok()?;
                    let sane = (0.01..100_000.0).contains(&v);
                    sane.then(|| (v * 100.0).round() as u32)
                };
                Self::Shape(hundredths(w)?, hundredths(h)?)
            }
        };
        to.fits().then_some(to)
    }

    /// Whether a picture can be it.
    fn fits(self) -> bool {
        match self {
            Self::Shape(w, h) => {
                w > 0 && h > 0 && w <= h.saturating_mul(LONGEST) && h <= w.saturating_mul(LONGEST)
            }
            Self::Size(w, h) => w.min(h) >= CROP_MIN_PX && w.max(h) <= SIDE_MAX_PX,
        }
    }
}

impl std::fmt::Display for Fill {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match *self {
            Self::Shape(w, h) if h % 100 == 0 => write!(f, "{}:{}", f64::from(w) / 100.0, h / 100),
            Self::Shape(w, h) => write!(f, "{w}:{h}"),
            Self::Size(w, h) => write!(f, "{w}x{h}"),
        }
    }
}

/// A clip's picture, stretched.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Stretch {
    /// The part of the picture taken: what is between its black bars.
    pub part: CropKey,
    /// What it is stretched to.
    pub to: Fill,
}

impl Stretch {
    /// A `frame` with black `bars` (shares of its width at each side, and of its height
    /// above and below) stretched to `to` without them. `None` where that changes
    /// nothing. Bars that would leave next to nothing are a dark clip's, not bars.
    pub fn over(bars: (f64, f64), frame: (u32, u32), to: Fill) -> Option<Self> {
        let (x, y) = if bars.0.max(bars.1) > MOST_BAR {
            (0.0, 0.0)
        } else {
            bars
        };
        let part = CropKey {
            at_us: 0,
            x,
            y,
            w: 1.0 - 2.0 * x,
            h: 1.0 - 2.0 * y,
        };
        let stretch = Self { part, to };
        let changes = part != CropKey::WHOLE || stretch.frame(frame) != frame;
        (frame.0 > 0 && frame.1 > 0 && changes).then_some(stretch)
    }

    /// Whether a `frame` with black `bars` holds a picture that was squeezed from 16:9:
    /// from square to 16:9, and not all of a 16:9 frame. A wider or an upright one never
    /// was, and one too dark to measure may not have been.
    pub fn squeezed(bars: (f64, f64), frame: (u32, u32)) -> bool {
        let (wide, tall) = (
            (1.0 - 2.0 * bars.0) * f64::from(frame.0),
            (1.0 - 2.0 * bars.1) * f64::from(frame.1),
        );
        let ratio = wide / tall.max(f64::MIN_POSITIVE);
        let full = Aspect::Wide.ratio();
        let whole = bars.0 <= 0.0 && bars.1 <= 0.0 && ratio > full * (1.0 - NEAR);
        !whole && (NARROWEST..=full * (1.0 + NEAR)).contains(&ratio)
    }

    /// The size of the stretched picture of a `source` this big.
    fn frame(&self, source: (u32, u32)) -> (u32, u32) {
        let (rw, rh) = match self.to {
            Fill::Size(w, h) => return (w, h),
            Fill::Shape(w, h) => (f64::from(w), f64::from(h)),
        };
        let (_, _, w, h) = self.part.pixels(source);
        let (w, h) = (f64::from(w), f64::from(h));
        let (w, h) = (w.max(h * rw / rh), h.max(w * rh / rw));
        let most = f64::from(SIDE_MAX_PX.max(source.0).max(source.1));
        let share = (most / w.max(h)).min(1.0);
        let even = |v: f64| ((v * share / 2.0).round() as u32) * 2;
        (even(w), even(h))
    }
}

/// What is taken of a picture (pixels: left, top, width, height) and the size it is
/// drawn at.
pub type Cut = ((u32, u32, u32, u32), (u32, u32));

/// A clip's frame grid: where frames start, so every cut lands on one.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Grid {
    fps: u32,
}

impl Grid {
    /// The grid of a clip at `fps`.
    pub fn new(fps: u32) -> Self {
        Self { fps: fps.max(1) }
    }

    /// Frames per second.
    pub fn fps(&self) -> u32 {
        self.fps
    }

    /// When `frame` starts, µs.
    pub fn time_of(&self, frame: u64) -> u64 {
        ((u128::from(frame) * u128::from(US) + u128::from(self.fps) / 2) / u128::from(self.fps))
            as u64
    }

    /// The frame showing at `us`. A frame's own time ([`Self::time_of`]) is rounded,
    /// so one a microsecond early is that frame's still.
    pub fn frame_at(&self, us: u64) -> u64 {
        ((u128::from(us) + 1) * u128::from(self.fps) / u128::from(US)) as u64
    }

    /// The frame boundary nearest `us`.
    pub fn snap(&self, us: u64) -> u64 {
        let frame = (u128::from(us) * u128::from(self.fps) + u128::from(US) / 2) / u128::from(US);
        self.time_of(frame as u64)
    }

    /// One frame, µs (rounded).
    pub fn frame_us(&self) -> u64 {
        self.time_of(1)
    }
}

/// What is at a timeline moment.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Spot {
    /// Piece `index` is playing, at this source time.
    Piece {
        /// Which piece.
        index: usize,
        /// Where in the source, µs.
        source_us: u64,
    },
    /// The gap before piece `before`.
    Gap {
        /// The piece after the gap.
        before: usize,
    },
    /// Past the end.
    End,
}

/// A piece's place on the timeline.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Span {
    /// Where its gap starts.
    pub gap: u64,
    /// Where it starts.
    pub start: u64,
    /// Where it ends.
    pub end: u64,
}

impl EditList {
    /// A fresh edit of `source`: all of it, `tracks` audio tracks as recorded.
    pub fn new(source: &str, duration_us: u64, tracks: usize) -> Self {
        Self {
            source: source.to_owned(),
            pieces: vec![Piece {
                gap_us: 0,
                from_us: 0,
                to_us: duration_us,
                ..Default::default()
            }],
            tracks: vec![TrackEdit::default(); tracks],
            ..Self::default()
        }
    }

    /// Track `i`'s edit (as recorded when the list has none for it).
    pub fn track(&self, i: usize) -> TrackEdit {
        self.tracks.get(i).copied().unwrap_or_default()
    }

    /// The crop, if any.
    pub fn crop(&self) -> Option<CropKey> {
        self.crop.first().copied()
    }

    /// How the clip's picture is stretched, if it is. The webcam file has a picture of
    /// its own, never stretched.
    pub fn stretch(&self) -> Option<Stretch> {
        let stretch = self.stretch.first().copied();
        stretch.filter(|s| !self.webcam && s.to.fits())
    }

    /// The size of the picture as edited, before its crop, of a clip's `source` size.
    pub fn frame(&self, source: (u32, u32)) -> (u32, u32) {
        self.stretch().map_or(source, |s| s.frame(source))
    }

    /// What an export takes of a clip's `source` picture (its pixels: left, top, width,
    /// height) and the size it is drawn at. `None` takes all of it as it is.
    pub fn cut(&self, source: (u32, u32)) -> Option<Cut> {
        let Some(Stretch { part, .. }) = self.stretch() else {
            let px = self.crop()?.pixels(source);
            return Some((px, (px.2, px.3)));
        };
        let crop = self.crop().unwrap_or(CropKey::WHOLE);
        let (_, _, w, h) = crop.pixels(self.frame(source));
        let taken = CropKey {
            at_us: 0,
            x: part.x + crop.x * part.w,
            y: part.y + crop.y * part.h,
            w: crop.w * part.w,
            h: crop.h * part.h,
        };
        Some((taken.pixels(source), (w, h)))
    }

    /// The timeline's length, µs.
    pub fn duration(&self) -> u64 {
        self.pieces.iter().map(|p| p.gap_us + p.span_len()).sum()
    }

    /// Every piece's place on the timeline.
    pub fn spans(&self) -> Vec<Span> {
        self.placed().map(|(span, _)| span).collect()
    }

    /// Every piece with its place on the timeline, in order, computed as it goes.
    fn placed(&self) -> impl Iterator<Item = (Span, &Piece)> {
        let mut t = 0;
        self.pieces.iter().map(move |p| {
            let gap = t;
            let start = gap + p.gap_us;
            t = start + p.span_len();
            (Span { gap, start, end: t }, p)
        })
    }

    /// The piece playing at timeline `t` and its place, or what is there instead.
    fn locate(&self, t: u64) -> Result<(usize, Span), Spot> {
        for (index, (span, _)) in self.placed().enumerate() {
            if t < span.start {
                return Err(Spot::Gap { before: index });
            }
            if t < span.end {
                return Ok((index, span));
            }
        }
        Err(Spot::End)
    }

    /// What plays at timeline time `t`.
    pub fn at(&self, t: u64) -> Spot {
        self.locate(t).map_or_else(
            |spot| spot,
            |(index, span)| {
                let piece = &self.pieces[index];
                let into = piece.source_len(t - span.start);
                Spot::Piece {
                    index,
                    source_us: (piece.from_us + into).min(piece.to_us.saturating_sub(1)),
                }
            },
        )
    }

    /// Every timeline time where source time `source_us` plays (a range of the
    /// source can be used twice).
    pub fn timeline_of(&self, source_us: u64) -> Vec<u64> {
        self.placed()
            .filter(|(_, p)| (p.from_us..p.to_us).contains(&source_us))
            .map(|(s, p)| s.start + p.timeline_len(source_us - p.from_us))
            .collect()
    }

    /// Timeline times worth snapping to: the ends, and every piece's edges.
    pub fn edges(&self) -> Vec<u64> {
        let mut out = vec![0, self.duration()];
        for (span, _) in self.placed() {
            out.extend([span.gap, span.start, span.end]);
        }
        out.sort_unstable();
        out.dedup();
        out
    }

    /// Splits the piece playing at timeline `t` there (the razor, C). Each side
    /// keeps at least a frame.
    pub fn razor(&mut self, t: u64, grid: Grid) -> bool {
        let t = grid.snap(t);
        let Spot::Piece { index, source_us } = self.at(t) else {
            return false;
        };
        let piece = self.pieces[index];
        let frame = grid.frame_us();
        if source_us < piece.from_us + frame || source_us + frame > piece.to_us {
            return false;
        }
        self.pieces[index].to_us = source_us;
        self.pieces[index].out = Transition::default();
        // Both sides keep its speed and pitch; its way in stays with the left,
        // its way out goes with the right, and they meet at a cut.
        self.pieces.insert(
            index + 1,
            Piece {
                gap_us: 0,
                from_us: source_us,
                into: Transition::default(),
                ..piece
            },
        );
        true
    }

    /// Piece `i` follows the one before it with nothing between.
    pub fn joined(&self, i: usize) -> bool {
        i > 0 && self.pieces.get(i).is_some_and(|p| p.gap_us == 0)
    }

    /// How piece `i` comes in and goes out, as it plays. Between two
    /// pieces, the later one's `into` says how they meet, each side giving half
    /// of its length (at most half of either piece); beside black, a dip or a
    /// dissolve is a fade, at most half of the piece. A length of nothing is a cut.
    pub fn meets(&self, i: usize) -> (Meet, Meet) {
        let Some(p) = self.pieces.get(i) else {
            return (Meet::Cut, Meet::Cut);
        };
        let beside_black = |t: Transition| match t.blend {
            Blend::Cut => Meet::Cut,
            Blend::Dissolve | Blend::Dip => match t.us.min(p.span_len() / 2) {
                0 => Meet::Cut,
                us => Meet::Black(us),
            },
        };
        let into = if self.joined(i) {
            self.cut_before(i)
        } else {
            beside_black(p.into)
        };
        let out = if self.joined(i + 1) {
            self.cut_before(i + 1)
        } else {
            beside_black(p.out)
        };
        (into, out)
    }

    /// How piece `j` meets the piece directly before it.
    fn cut_before(&self, j: usize) -> Meet {
        let (a, b) = (self.pieces[j - 1], self.pieces[j]);
        let half = (b.into.us / 2).min(a.span_len() / 2).min(b.span_len() / 2);
        match (b.into.blend, half) {
            (Blend::Cut, _) | (_, 0) => Meet::Cut,
            (Blend::Dissolve, h) => Meet::Dissolve(h),
            (Blend::Dip, h) => Meet::Black(h),
        }
    }

    /// What shows at timeline `t` besides the piece playing there: how
    /// dark a dip or a fade has made it, and the piece crossing it in a dissolve.
    pub fn look(&self, t: u64) -> Look {
        let (index, span) = match self.locate(t) {
            Ok(found) => found,
            // Past the last piece its last picture holds, faded all the
            // way when the piece fades out.
            Err(Spot::End) => {
                let faded = self
                    .pieces
                    .len()
                    .checked_sub(1)
                    .is_some_and(|last| matches!(self.meets(last).1, Meet::Black(_)));
                return Look {
                    black: if faded { 1.0 } else { 0.0 },
                    ..Look::default()
                };
            }
            Err(Spot::Gap { .. } | Spot::Piece { .. }) => return Look::default(),
        };
        let (into, out) = self.meets(index);
        let ramp = |x: u64, of: u64| (x as f64 / of.max(1) as f64).clamp(0.0, 1.0) as f32;
        let mut look = Look::default();
        match into {
            Meet::Black(d) if t < span.start + d => {
                look.black = 1.0 - ramp(t - span.start, d);
            }
            Meet::Dissolve(h) if t < span.start + h => {
                // Past the end of the piece before: more of its source.
                let a = self.pieces[index - 1];
                look.with = Some(With {
                    index: index - 1,
                    source_us: a.to_us + a.source_len(t - span.start),
                    weight: 1.0 - ramp(t + h - span.start, 2 * h),
                });
            }
            Meet::Cut | Meet::Black(_) | Meet::Dissolve(_) => {}
        }
        match out {
            Meet::Black(d) if t + d >= span.end => {
                look.black = look.black.max(ramp(t + d - span.end, d));
            }
            Meet::Dissolve(h) if t + h >= span.end => {
                // Before the start of the piece after: its source leading in.
                let b = self.pieces[index + 1];
                look.with = Some(With {
                    index: index + 1,
                    source_us: b.from_us.saturating_sub(b.source_len(span.end - t)),
                    weight: ramp(t + h - span.end, 2 * h),
                });
            }
            Meet::Cut | Meet::Black(_) | Meet::Dissolve(_) => {}
        }
        look
    }

    /// Takes piece `i` out, leaving a gap where it was (Delete). The last piece
    /// cannot go.
    pub fn lift(&mut self, i: usize) -> bool {
        self.take_out(i, true)
    }

    /// Takes piece `i` out and closes up after it (ripple delete, Shift+Delete):
    /// everything after moves earlier by its length. The last piece cannot go.
    pub fn ripple(&mut self, i: usize) -> bool {
        self.take_out(i, false)
    }

    /// Takes piece `i` out, the piece after keeping its place on the timeline
    /// (`leave_gap`) or moving up by its length. The last piece cannot go.
    fn take_out(&mut self, i: usize, leave_gap: bool) -> bool {
        if i >= self.pieces.len() || self.pieces.len() < 2 {
            return false;
        }
        let piece = self.pieces.remove(i);
        if let Some(next) = self.pieces.get_mut(i) {
            next.gap_us += piece.gap_us + if leave_gap { piece.span_len() } else { 0 };
        }
        self.tidy();
        true
    }

    /// Closes the gap before piece `i`.
    pub fn close_gap(&mut self, i: usize) -> bool {
        match self.pieces.get_mut(i) {
            Some(piece) if piece.gap_us > 0 => {
                piece.gap_us = 0;
                true
            }
            _ => false,
        }
    }

    /// The piece playing at timeline `t` starts there from now (in, I); the rest
    /// closes up. It keeps at least a frame.
    pub fn trim_in(&mut self, t: u64, grid: Grid) -> bool {
        let Spot::Piece { index, source_us } = self.at(grid.snap(t)) else {
            return false;
        };
        let piece = &mut self.pieces[index];
        if source_us == piece.from_us || source_us + grid.frame_us() > piece.to_us {
            return false;
        }
        piece.from_us = source_us;
        true
    }

    /// The piece playing at timeline `t` ends there from now (out, O). It keeps at
    /// least a frame.
    pub fn trim_out(&mut self, t: u64, grid: Grid) -> bool {
        let t = grid.snap(t);
        let Spot::Piece { index, source_us } = self.at(t) else {
            return false;
        };
        let piece = &mut self.pieces[index];
        if source_us < piece.from_us + grid.frame_us() {
            return false;
        }
        piece.to_us = source_us;
        true
    }

    /// Piece `i`'s head moves to source time `from_us` (a drag of its left edge).
    /// Its end stays where it is on the timeline: the gap before it gives
    /// or takes the difference, so the pieces around it do not move. It cannot
    /// reach back past its gap's start; the first piece, with nothing before it,
    /// takes the difference from the timeline instead. It keeps at least a frame.
    pub fn trim_head(&mut self, i: usize, from_us: u64, grid: Grid) -> bool {
        let Some(p) = self.pieces.get(i).copied() else {
            return false;
        };
        // At its speed, the gap's room is this much of the source.
        let lo = if i == 0 {
            0
        } else {
            p.to_us
                .saturating_sub(p.source_len(p.gap_us + p.span_len()))
                .max(p.from_us.saturating_sub(p.source_len(p.gap_us)))
        };
        let hi = p.to_us.saturating_sub(grid.frame_us()).max(lo);
        let mut from = grid.snap(from_us).clamp(lo, hi);
        // Slowed, a source µs is several of the timeline's: back one or two where
        // rounding took more than the gap has.
        let fits = p.gap_us + p.span_len();
        while i > 0 && from < hi && (Piece { from_us: from, ..p }).span_len() > fits {
            from += 1;
        }
        if from == p.from_us {
            return false;
        }
        let piece = &mut self.pieces[i];
        piece.from_us = from;
        if i > 0 {
            // Its end stays put: the gap takes what its length gave.
            let now = piece.span_len();
            piece.gap_us = (p.gap_us + p.span_len()).saturating_sub(now);
        }
        true
    }

    /// Piece `i`'s tail moves to source time `to_us` (a drag of its right edge).
    /// The gap after it gives or takes the difference, so the next piece
    /// does not move; it cannot reach past that gap, nor past `source_us`, the
    /// clip's end. It keeps at least a frame.
    pub fn trim_tail(&mut self, i: usize, to_us: u64, source_us: u64, grid: Grid) -> bool {
        let Some(p) = self.pieces.get(i).copied() else {
            return false;
        };
        let room = self
            .pieces
            .get(i + 1)
            .map_or(u64::MAX, |n| p.source_len(n.gap_us));
        let lo = p.from_us + grid.frame_us();
        let hi = p.to_us.saturating_add(room).min(source_us).max(lo);
        let mut to = grid.snap(to_us).clamp(lo, hi);
        // As at the head: no more than the gap after it has.
        let gap = self.pieces.get(i + 1).map_or(u64::MAX, |n| n.gap_us);
        let fits = p.span_len().saturating_add(gap);
        while to > lo && (Piece { to_us: to, ..p }).span_len() > fits {
            to -= 1;
        }
        if to == p.to_us {
            return false;
        }
        self.pieces[i].to_us = to;
        let now = self.pieces[i].span_len();
        if let Some(next) = self.pieces.get_mut(i + 1) {
            // The next piece stays put: its gap takes what this length gave.
            next.gap_us = (next.gap_us + p.span_len()).saturating_sub(now);
        }
        true
    }

    /// Piece `i` moves to place `j` in the order (a drag along the timeline, or
    /// Alt+arrow): what followed it closes up, and what follows its new
    /// place makes room. It lands with no gap before it.
    pub fn move_piece(&mut self, i: usize, j: usize) -> bool {
        let n = self.pieces.len();
        if i >= n || j >= n || i == j {
            return false;
        }
        let p = self.pieces.remove(i);
        if let Some(next) = self.pieces.get_mut(i) {
            next.gap_us += p.gap_us;
        }
        self.pieces.insert(j, Piece { gap_us: 0, ..p });
        self.tidy();
        true
    }

    /// Piece `i` plays at `pct` percent of recorded speed, kept within
    /// [`SPEED_MIN`] and [`SPEED_MAX`]. It grows or shrinks on the timeline;
    /// what follows moves with its end.
    pub fn set_speed(&mut self, i: usize, pct: u16) -> bool {
        self.set_piece(i, |p| &mut p.speed_pct, pct.clamp(SPEED_MIN, SPEED_MAX))
    }

    /// Piece `i` comes in this way.
    pub fn set_into(&mut self, i: usize, into: Transition) -> bool {
        self.set_piece(i, |p| &mut p.into, into)
    }

    /// Piece `i` goes out to black this way.
    pub fn set_out(&mut self, i: usize, out: Transition) -> bool {
        self.set_piece(i, |p| &mut p.out, out)
    }

    /// Sets one field of piece `i` to `value`; whether it changed.
    fn set_piece<T: PartialEq>(
        &mut self,
        i: usize,
        field: impl FnOnce(&mut Piece) -> &mut T,
        value: T,
    ) -> bool {
        let Some(slot) = self.pieces.get_mut(i).map(field) else {
            return false;
        };
        let changed = *slot != value;
        *slot = value;
        changed
    }

    /// A title at timeline `at_us`, [`TITLE_US`] long or to the end, in the lower
    /// third; its place among the titles. `None` past the end.
    pub fn add_title(&mut self, at_us: u64) -> Option<usize> {
        let end = self.duration();
        if at_us >= end {
            return None;
        }
        let title = Title {
            from_us: at_us,
            to_us: (at_us + TITLE_US).min(end),
            ..Title::default()
        };
        let i = self.titles.partition_point(|t| t.from_us <= at_us);
        self.titles.insert(i, title);
        Some(i)
    }

    /// Title `i` becomes `title`, kept in start order; its new place. A title of
    /// nothing, in time or words, is still kept: words are typed into it.
    pub fn set_title(&mut self, i: usize, title: Title) -> Option<usize> {
        if i >= self.titles.len() || self.titles[i] == title {
            return None;
        }
        let mut title = title;
        title.to_us = title.to_us.max(title.from_us);
        title.x = title.x.clamp(0.0, 1.0);
        title.y = title.y.clamp(0.0, 1.0);
        title.size = title
            .size
            .clamp(TITLE_SIZES[0], TITLE_SIZES[TITLE_SIZES.len() - 1]);
        self.titles.remove(i);
        let j = self.titles.partition_point(|t| t.from_us <= title.from_us);
        self.titles.insert(j, title);
        Some(j)
    }

    /// Takes title `i` out.
    pub fn remove_title(&mut self, i: usize) -> bool {
        if i < self.titles.len() {
            self.titles.remove(i);
            true
        } else {
            false
        }
    }

    /// Piece `i`'s sound keeps its pitch at other speeds, or moves with them.
    pub fn set_keep_pitch(&mut self, i: usize, keep: bool) -> bool {
        self.set_piece(i, |p| &mut p.keep_pitch, keep)
    }

    /// Sets track `i`'s part in the export.
    pub fn set_track(&mut self, i: usize, edit: TrackEdit) -> bool {
        let edit = TrackEdit {
            on: edit.on,
            volume: if edit.volume.is_finite() {
                edit.volume.clamp(0.0, VOLUME_MAX)
            } else {
                1.0
            },
        };
        if self.track(i) == edit {
            return false;
        }
        if self.tracks.len() <= i {
            self.tracks.resize(i + 1, TrackEdit::default());
        }
        self.tracks[i] = edit;
        true
    }

    /// Sets the crop, or removes it.
    pub fn set_crop(&mut self, crop: Option<CropKey>) -> bool {
        let crop: Vec<CropKey> = crop.into_iter().collect();
        if self.crop == crop {
            return false;
        }
        self.crop = crop;
        true
    }

    /// Stretches the clip's picture, or shows it as recorded.
    pub fn set_stretch(&mut self, stretch: Option<Stretch>) -> bool {
        let stretch: Vec<Stretch> = stretch.into_iter().collect();
        let changed = self.stretch != stretch;
        self.stretch = stretch;
        changed
    }

    /// Takes the picture from the webcam file, or from the clip.
    pub fn set_webcam(&mut self, webcam: bool) -> bool {
        let changed = self.webcam != webcam;
        self.webcam = webcam;
        changed
    }

    /// Adds a marker at source time `source_us`, or removes the one within half a
    /// frame of it.
    pub fn toggle_marker(&mut self, source_us: u64, grid: Grid) -> bool {
        let at = grid.snap(source_us);
        let near = grid.frame_us() / 2;
        if let Some(i) = self.markers.iter().position(|m| m.abs_diff(at) <= near) {
            self.markers.remove(i);
        } else {
            let i = self.markers.partition_point(|m| *m < at);
            self.markers.insert(i, at);
        }
        true
    }

    /// This list with every number finite: a title's or a track's that is not
    /// takes its default, and a crop with one is dropped, so the file it is saved
    /// in loads again.
    pub fn finite(mut self) -> EditList {
        let title = Title::default();
        for t in &mut self.titles {
            for (v, default) in [
                (&mut t.x, title.x),
                (&mut t.y, title.y),
                (&mut t.size, title.size),
            ] {
                if !v.is_finite() {
                    *v = default;
                }
            }
        }
        let volume = TrackEdit::default().volume;
        for t in &mut self.tracks {
            if !t.volume.is_finite() {
                t.volume = volume;
            }
        }
        let finite = |k: &CropKey| [k.x, k.y, k.w, k.h].iter().all(|v| v.is_finite());
        self.crop.retain(finite);
        self.stretch.retain(|s| finite(&s.part));
        self
    }

    /// Keeps the rules: no empty pieces, no gap before the first piece, every
    /// piece inside a source of `duration_us` (when given) and no gap longer than
    /// that source at its slowest, markers sorted.
    pub fn tidy_to(&mut self, duration_us: Option<u64>) {
        if let Some(d) = duration_us {
            // A gap is what removed pieces of this clip left: at most the whole
            // clip at its slowest. A longer one (a damaged file) would ask an
            // export for that much black and silence.
            let longest_gap = d.saturating_mul(100) / u64::from(SPEED_MIN);
            for p in &mut self.pieces {
                p.to_us = p.to_us.min(d);
                p.from_us = p.from_us.min(p.to_us);
                p.gap_us = p.gap_us.min(longest_gap);
            }
        }
        for p in &mut self.pieces {
            p.speed_pct = p.speed() as u16;
        }
        self.tidy();
        self.markers.sort_unstable();
        self.markers.dedup();
    }

    fn tidy(&mut self) {
        let mut carried = 0;
        self.pieces.retain_mut(|p| {
            if p.is_empty() {
                carried += p.gap_us;
                return false;
            }
            p.gap_us += std::mem::take(&mut carried);
            true
        });
        if let Some(first) = self.pieces.first_mut() {
            first.gap_us = 0;
        }
    }
}

/// The nearest of `targets` within `reach` of `t`, or `t` itself.
pub fn snap(t: u64, targets: &[u64], reach: u64) -> u64 {
    targets
        .iter()
        .copied()
        .filter(|x| x.abs_diff(t) <= reach)
        .min_by_key(|x| x.abs_diff(t))
        .unwrap_or(t)
}

impl Schema for EditList {
    const NAME: &'static str = "edits";
    const VERSION: u32 = 5;
    const FORMAT: Format = Format::Json;
    const MIGRATIONS: &'static [Migration] = &[v1_to_v2, v2_to_v3, v3_to_v4, adds_only];

    fn example() -> Self {
        Self {
            pieces: vec![Piece::default()],
            tracks: vec![TrackEdit::default()],
            crop: vec![CropKey::default()],
            stretch: vec![Stretch::default()],
            markers: vec![0],
            titles: vec![Title::default()],
            ..Self::default()
        }
    }
}

/// v2 gives each piece a speed: as recorded, its pitch kept.
fn v1_to_v2(doc: &mut serde_json::Map<String, serde_json::Value>) -> Result<(), String> {
    let Some(serde_json::Value::Array(pieces)) = doc.get_mut("pieces") else {
        return Ok(());
    };
    for piece in pieces
        .iter_mut()
        .filter_map(serde_json::Value::as_object_mut)
    {
        piece.entry("speed_pct").or_insert(100.into());
        piece.entry("keep_pitch").or_insert(true.into());
    }
    Ok(())
}

/// v3 gives each piece a way in and out: cuts, as before.
fn v2_to_v3(doc: &mut serde_json::Map<String, serde_json::Value>) -> Result<(), String> {
    let Some(serde_json::Value::Array(pieces)) = doc.get_mut("pieces") else {
        return Ok(());
    };
    let cut = || serde_json::json!({ "blend": "cut", "us": TRANSITION_US });
    for piece in pieces
        .iter_mut()
        .filter_map(serde_json::Value::as_object_mut)
    {
        piece.entry("into").or_insert_with(cut);
        piece.entry("out").or_insert_with(cut);
    }
    Ok(())
}

/// v4 adds titles: none.
fn v3_to_v4(doc: &mut serde_json::Map<String, serde_json::Value>) -> Result<(), String> {
    doc.entry("titles").or_insert_with(|| serde_json::json!([]));
    Ok(())
}

/// Every state an edit went through: undo and redo move between them exactly.
#[derive(Clone, Debug, PartialEq)]
pub struct History<T> {
    past: Vec<T>,
    now: T,
    future: Vec<T>,
}

/// Steps kept for undo: plenty for one clip, and bounded.
pub const HISTORY_STEPS: usize = 1000;

impl<T: Clone + PartialEq> History<T> {
    /// Starts at `now`, with nothing to undo.
    pub fn new(now: T) -> Self {
        Self {
            past: Vec::new(),
            now,
            future: Vec::new(),
        }
    }

    /// The current state.
    pub fn now(&self) -> &T {
        &self.now
    }

    /// Moves to `next` as a new step. Nothing happens if it is the same.
    pub fn push(&mut self, next: T) -> bool {
        if next == self.now {
            return false;
        }
        self.past.push(std::mem::replace(&mut self.now, next));
        if self.past.len() > HISTORY_STEPS {
            self.past.remove(0);
        }
        self.future.clear();
        true
    }

    /// Changes the current step in place, as a drag in progress does after its
    /// first [`History::push`]: the whole drag is one step.
    pub fn amend(&mut self, next: T) {
        if next != self.now {
            self.now = next;
            self.future.clear();
        }
    }

    /// Takes the last step back as if it was never made: a drag called off, which
    /// redo must not bring back.
    pub fn forget(&mut self) -> bool {
        let before = self.past.pop();
        let back = before.is_some();
        if let Some(before) = before {
            self.now = before;
        }
        back
    }

    /// Back one step.
    pub fn undo(&mut self) -> bool {
        match self.past.pop() {
            Some(before) => {
                self.future.push(std::mem::replace(&mut self.now, before));
                true
            }
            None => false,
        }
    }

    /// Forward one step.
    pub fn redo(&mut self) -> bool {
        match self.future.pop() {
            Some(after) => {
                self.past.push(std::mem::replace(&mut self.now, after));
                true
            }
            None => false,
        }
    }

    /// Something to undo.
    pub fn can_undo(&self) -> bool {
        !self.past.is_empty()
    }

    /// Something to redo.
    pub fn can_redo(&self) -> bool {
        !self.future.is_empty()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::schema::{load, to_text};

    impl EditList {
        /// Nothing changed from [`EditList::new`] for a clip this long.
        fn is_untouched(&self, duration_us: u64) -> bool {
            let fresh = EditList::new(&self.source, duration_us, self.tracks.len());
            self.pieces == fresh.pieces
                && self.tracks.iter().all(|t| *t == TrackEdit::default())
                && self.crop.is_empty()
                && self.stretch.is_empty()
                && !self.webcam
                && self.markers.is_empty()
                && self.titles.is_empty()
        }

        /// The titles showing at timeline `t`, each with how much of it shows.
        fn titles_at(&self, t: u64) -> Vec<(usize, f32)> {
            self.titles
                .iter()
                .enumerate()
                .filter(|(_, title)| !title.words.trim().is_empty())
                .map(|(i, title)| (i, title.shown(t)))
                .filter(|(_, shown)| *shown > 0.0)
                .collect()
        }
    }

    const S: u64 = US;

    fn grid() -> Grid {
        Grid::new(60)
    }

    /// A 10 s clip cut into three: 0-2 s, 2-6 s, 6-10 s.
    fn three() -> EditList {
        let mut e = EditList::new("a.mp4", 10 * S, 2);
        assert!(e.razor(2 * S, grid()));
        assert!(e.razor(6 * S, grid()));
        e
    }

    #[test]
    fn pieces_meet_as_their_transitions_say_within_half_of_either() {
        // Pieces at 0-2, 2-6 and 6-10 s.
        let mut e = three();
        assert_eq!(e.meets(1), (Meet::Cut, Meet::Cut));
        let dissolve = Transition {
            blend: Blend::Dissolve,
            us: S,
        };
        // The middle piece dissolves in: half a second either side of the cut.
        assert!(e.set_into(1, dissolve));
        assert!(!e.set_into(1, dissolve));
        assert_eq!(e.meets(0).1, Meet::Dissolve(S / 2));
        assert_eq!(e.meets(1).0, Meet::Dissolve(S / 2));
        // Two seconds is more than half of the first piece: a second each side.
        e.set_into(
            1,
            Transition {
                us: 4 * S,
                ..dissolve
            },
        );
        assert_eq!(e.meets(1).0, Meet::Dissolve(S));
        // A dip: out and in, half each.
        e.set_into(
            2,
            Transition {
                blend: Blend::Dip,
                us: S,
            },
        );
        assert_eq!(e.meets(1).1, Meet::Black(S / 2));
        assert_eq!(e.meets(2).0, Meet::Black(S / 2));
        // Beside black, a fade: the first piece's way in, the last one's way out.
        e.set_into(
            0,
            Transition {
                blend: Blend::Dissolve,
                us: S,
            },
        );
        e.set_out(
            2,
            Transition {
                blend: Blend::Dip,
                us: 3 * S,
            },
        );
        assert_eq!(e.meets(0).0, Meet::Black(S));
        assert_eq!(e.meets(2).1, Meet::Black(2 * S));
        // Its end holds the last picture faded all the way.
        assert!((e.look(e.duration()).black - 1.0).abs() < 1e-6);
        // A piece's way out means nothing while another follows it directly;
        // after a gap opens, it fades out and the next fades in.
        e.set_out(
            0,
            Transition {
                blend: Blend::Dip,
                us: S,
            },
        );
        assert_eq!(e.meets(0).1, Meet::Dissolve(S));
        e.lift(1);
        assert_eq!(e.meets(0).1, Meet::Black(S));
        // A length of nothing is a cut.
        e.set_into(
            1,
            Transition {
                blend: Blend::Dip,
                us: 0,
            },
        );
        assert_eq!(e.meets(1).0, Meet::Cut);
    }

    #[test]
    fn a_dissolve_shows_more_of_each_piece_and_a_dip_goes_through_black() {
        let mut e = three();
        e.set_into(
            1,
            Transition {
                blend: Blend::Dissolve,
                us: S,
            },
        );
        // Away from it, nothing else shows.
        assert_eq!(e.look(S), Look::default());
        // Before the cut, the piece after leads in from before its start, rising
        // to half at the cut; after it, the piece before carries on past its end.
        let before = e.look(2 * S - S / 4);
        let with = before.with.expect("the next piece");
        assert_eq!((with.index, with.source_us), (1, 2 * S - S / 4));
        assert!((with.weight - 0.25).abs() < 1e-6);
        let after = e.look(2 * S + S / 4).with.expect("the piece before");
        assert_eq!((after.index, after.source_us), (0, 2 * S + S / 4));
        assert!((after.weight - 0.25).abs() < 1e-6);
        assert_eq!(e.look(2 * S + S / 2), Look::default());
        // At another speed, its source moves at its speed.
        e.set_speed(1, 200);
        let lead = e.look(2 * S - S / 4).with.expect("the next piece");
        assert_eq!(lead.source_us, 2 * S - S / 2);
        // A dip: dark at the cut, clear half its length either side.
        e.set_into(
            2,
            Transition {
                blend: Blend::Dip,
                us: S,
            },
        );
        let cut = e.spans()[2].start;
        assert!((e.look(cut).black - 1.0).abs() < 1e-6);
        assert!((e.look(cut - S / 4).black - 0.5).abs() < 1e-6);
        assert!((e.look(cut + S / 4).black - 0.5).abs() < 1e-6);
        assert_eq!(e.look(cut + S / 2).black, 0.0);
        // The clip's start leads in from nothing before it.
        e.set_into(
            0,
            Transition {
                blend: Blend::Dissolve,
                us: S,
            },
        );
        e.set_into(
            1,
            Transition {
                blend: Blend::Dissolve,
                us: 4 * S,
            },
        );
        let first = e.look(S / 2);
        assert_eq!(first.black, 0.5);
    }

    #[test]
    fn the_razor_keeps_the_way_in_left_and_the_way_out_right() {
        let mut e = EditList::new("a.mp4", 10 * S, 1);
        let fade = Transition {
            blend: Blend::Dip,
            us: S,
        };
        e.set_into(0, fade);
        e.set_out(0, fade);
        assert!(e.razor(5 * S, grid()));
        assert_eq!(
            (e.pieces[0].into, e.pieces[0].out),
            (fade, Transition::default())
        );
        assert_eq!(
            (e.pieces[1].into, e.pieces[1].out),
            (Transition::default(), fade)
        );
        assert_eq!(e.meets(0).1, Meet::Cut);
    }

    #[test]
    fn a_title_fades_in_and_out_and_keeps_its_place_in_order() {
        let mut e = three();
        assert_eq!(e.add_title(8 * S), Some(0));
        // Near the end: as long as there is.
        assert_eq!(e.titles[0].to_us, 10 * S);
        assert_eq!(e.add_title(10 * S), None);
        assert_eq!(e.add_title(S), Some(0));
        assert_eq!(e.titles[0].to_us, 4 * S);
        // No words: nothing shows.
        assert!(e.titles_at(2 * S).is_empty());
        let mut t = e.titles[0].clone();
        t.words = "GG".into();
        assert_eq!(e.set_title(0, t.clone()), Some(0));
        assert_eq!(e.set_title(0, t.clone()), None);
        // Fading in over 0.2 s, out over the last 0.2 s.
        assert!(e.titles_at(S).is_empty(), "nothing at its first moment");
        let rising = e.titles_at(S + S / 10);
        assert_eq!(rising.len(), 1);
        assert!((rising[0].1 - 0.5).abs() < 1e-6);
        assert_eq!(e.titles_at(2 * S), [(0, 1.0)]);
        assert!((e.titles_at(4 * S - S / 10)[0].1 - 0.5).abs() < 1e-6);
        assert!(e.titles_at(4 * S).is_empty());
        // Moved later, it takes its place in order; kept within the frame.
        t.from_us = 9 * S;
        t.to_us = 9 * S + S / 2;
        t.x = 1.5;
        assert_eq!(e.set_title(0, t), Some(1));
        assert_eq!(e.titles[1].x, 1.0);
        // Sizes step and stop.
        let mut big = e.titles[1].clone();
        big.size = TITLE_SIZES[4];
        assert_eq!(big.step_size(true), TITLE_SIZES[4]);
        assert_eq!(big.step_size(false), TITLE_SIZES[3]);
        assert!(e.remove_title(0));
        assert_eq!(e.titles.len(), 1);
    }

    #[test]
    fn lengths_step_and_stop_at_the_ends() {
        assert_eq!(step_length(TRANSITION_US, true), 1_000_000);
        assert_eq!(step_length(TRANSITION_US, false), 250_000);
        assert_eq!(step_length(250_000, false), 250_000);
        assert_eq!(step_length(2_000_000, true), 2_000_000);
        assert_eq!(step_length(700_000, false), 500_000);
    }

    #[test]
    fn a_trimmed_head_leaves_the_pieces_around_it_where_they_are() {
        let mut e = three();
        let before = e.spans();
        // The middle piece starts a second later: a gap opens before it, its end
        // stays put, and so does everything after.
        assert!(e.trim_head(1, 3 * S, grid()));
        assert_eq!(e.pieces[1].from_us, 3 * S);
        assert_eq!(e.pieces[1].gap_us, S);
        assert_eq!(e.spans()[1].end, before[1].end);
        assert_eq!(e.spans()[2], before[2]);
        // Back out, but no further than the gap it opened.
        assert!(e.trim_head(1, 0, grid()));
        assert_eq!((e.pieces[1].from_us, e.pieces[1].gap_us), (2 * S, 0));
        assert!(!e.trim_head(1, 0, grid()), "nothing changed");
        // At most down to a frame.
        assert!(e.trim_head(1, 9 * S, grid()));
        assert_eq!(e.pieces[1].len(), grid().frame_us());
        // The first piece has nothing before it: the timeline takes the change.
        let mut e = three();
        assert!(e.trim_head(0, S, grid()));
        assert_eq!(e.pieces[0].gap_us, 0);
        assert_eq!(e.duration(), 9 * S);
        assert!(e.trim_head(0, 0, grid()));
        assert_eq!(e.duration(), 10 * S);
    }

    #[test]
    fn a_trimmed_tail_gives_its_room_to_the_gap_after_it() {
        let mut e = three();
        let before = e.spans();
        assert!(e.trim_tail(0, S, 10 * S, grid()));
        assert_eq!(e.pieces[0].to_us, S);
        assert_eq!(e.pieces[1].gap_us, S);
        let (now, was) = (e.spans()[1], before[1]);
        assert_eq!(
            (now.start, now.end),
            (was.start, was.end),
            "the next piece stays"
        );
        // Out again, no further than the next piece.
        assert!(e.trim_tail(0, 5 * S, 10 * S, grid()));
        assert_eq!((e.pieces[0].to_us, e.pieces[1].gap_us), (2 * S, 0));
        // The last piece can grow to the clip's end, not past it.
        assert!(e.trim_tail(2, 8 * S, 10 * S, grid()));
        assert!(e.trim_tail(2, 20 * S, 10 * S, grid()));
        assert_eq!(e.pieces[2].to_us, 10 * S);
        // At least a frame.
        assert!(e.trim_tail(1, 0, 10 * S, grid()));
        assert_eq!(e.pieces[1].len(), grid().frame_us());
    }

    #[test]
    fn a_faster_piece_takes_less_of_the_timeline_and_what_follows_moves_up() {
        let mut e = three();
        // The middle 4 s at 2x take 2 s: the last piece starts 2 s sooner.
        assert!(e.set_speed(1, 200));
        assert!(!e.set_speed(1, 200), "no change");
        let spans = e.spans();
        assert_eq!((spans[1].start, spans[1].end), (2 * S, 4 * S));
        assert_eq!((spans[2].start, spans[2].end), (4 * S, 8 * S));
        assert_eq!(e.duration(), 8 * S);
        // A second into it is two seconds into its source, and back again.
        assert_eq!(
            e.at(3 * S),
            Spot::Piece {
                index: 1,
                source_us: 4 * S
            }
        );
        assert_eq!(e.timeline_of(4 * S), [3 * S]);
        // Slower stretches it: a quarter speed makes 4 s last 16 s.
        assert!(e.set_speed(1, 25));
        assert_eq!(e.spans()[1].end, 18 * S);
        // Kept within a quarter and four times; a cut keeps it on both sides.
        assert!(e.set_speed(1, 1_000));
        assert_eq!(e.pieces[1].speed_pct, SPEED_MAX);
        assert!(e.set_keep_pitch(1, false));
        assert!(e.razor(2 * S + S / 2, grid()));
        assert_eq!(e.pieces[1].to_us, 4 * S);
        assert!(
            e.pieces[1..3]
                .iter()
                .all(|p| p.speed_pct == 400 && !p.keep_pitch)
        );
        assert_eq!(e.pieces[2].from_us, 4 * S);
    }

    #[test]
    fn a_fast_piece_trims_by_its_edges_and_its_neighbors_stay_put() {
        let mut e = three();
        e.set_speed(1, 200);
        let before = e.spans();
        // Its head a second later in the source: half a second on the timeline,
        // taken by the gap before it.
        assert!(e.trim_head(1, 3 * S, grid()));
        let after = e.spans();
        assert_eq!(after[1].start, before[1].start + S / 2);
        assert_eq!(
            (after[1].end, after[2].start),
            (before[1].end, before[2].start)
        );
        // It can reach back only as far as the gap gives: half a second of
        // timeline is a second of its source.
        assert!(e.trim_head(1, 0, grid()));
        assert_eq!(e.pieces[1].from_us, 2 * S);
        assert_eq!(e.spans()[1].start, 2 * S);
        // Its tail a second sooner opens half a second before the next piece.
        assert!(e.trim_tail(1, 5 * S, 10 * S, grid()));
        let after = e.spans();
        assert_eq!(after[1].end, before[1].end - S / 2);
        assert_eq!(after[2].start, before[2].start);
        assert_eq!(e.pieces[2].gap_us, S / 2);
        // And back out as far as that gap gives.
        assert!(e.trim_tail(1, 10 * S, 10 * S, grid()));
        assert_eq!(e.pieces[1].to_us, 6 * S);
        assert_eq!(e.pieces[2].gap_us, 0);
    }

    #[test]
    fn speeds_step_through_the_list_and_stop_at_the_ends() {
        assert_eq!(step_speed(100, true), 125);
        assert_eq!(step_speed(100, false), 75);
        assert_eq!(step_speed(110, true), 125, "between steps: the next one");
        assert_eq!(step_speed(400, true), 400);
        assert_eq!(step_speed(25, false), 25);
        let odd = Piece {
            speed_pct: 0,
            ..Piece::default()
        };
        assert_eq!(odd.speed(), 100, "out of range plays as recorded");
    }

    #[test]
    fn a_moved_piece_closes_up_behind_it_and_lands_with_no_gap() {
        let mut e = three();
        assert!(e.lift(1));
        // 0-2 s, a 4 s gap, 6-10 s: the last piece goes first.
        assert!(e.move_piece(1, 0));
        assert_eq!(e.pieces[0].from_us, 6 * S);
        assert_eq!(e.pieces[0].gap_us, 0);
        assert_eq!(e.pieces[1].from_us, 0);
        assert_eq!(e.pieces[1].gap_us, 0, "its gap went with what it left");
        assert_eq!(e.duration(), 6 * S);
        let mut e = three();
        assert!(e.move_piece(0, 2));
        let froms: Vec<u64> = e.pieces.iter().map(|p| p.from_us).collect();
        assert_eq!(froms, [2 * S, 6 * S, 0]);
        assert_eq!(e.duration(), 10 * S);
        assert!(!e.move_piece(1, 1));
        assert!(!e.move_piece(3, 0));
    }

    #[test]
    fn a_fresh_edit_is_the_whole_clip() {
        let e = EditList::new("a.mp4", 10 * S, 2);
        assert_eq!(e.duration(), 10 * S);
        assert!(e.is_untouched(10 * S));
        assert_eq!(
            e.at(0),
            Spot::Piece {
                index: 0,
                source_us: 0
            }
        );
        assert_eq!(e.at(10 * S), Spot::End);
        assert_eq!(e.track(1), TrackEdit::default());
        assert_eq!(e.track(7), TrackEdit::default());
    }

    #[test]
    fn the_frame_grid_is_exact() {
        let g = Grid::new(60);
        assert_eq!(g.time_of(60), S);
        assert_eq!(g.time_of(1), 16_667);
        assert_eq!(g.frame_at(g.time_of(12_345)), 12_345);
        assert_eq!(g.snap(16_000), 16_667);
        assert_eq!(g.snap(8_000), 0);
        assert_eq!(g.frame_at(16_600), 0, "just before frame 1 starts");
        let g = Grid::new(30);
        assert_eq!(g.snap(1_000_010), S);
        assert_eq!(g.frame_at(S), 30);
    }

    #[test]
    fn the_razor_splits_on_a_frame_and_keeps_both_sides() {
        let mut e = EditList::new("a.mp4", 10 * S, 0);
        // Off the grid: lands on the nearest frame.
        assert!(e.razor(3 * S + 4_000, grid()));
        assert_eq!(e.pieces[0].to_us, 3 * S);
        assert_eq!(e.pieces[1].from_us, 3 * S);
        assert_eq!(e.duration(), 10 * S);
        // At an existing cut, or a frame from an edge: nothing.
        assert!(!e.razor(3 * S, grid()));
        assert!(!e.razor(grid().frame_us() / 2, grid()));
        assert!(!e.razor(10 * S, grid()));
    }

    #[test]
    fn lift_leaves_a_gap_and_ripple_closes_up() {
        let mut lifted = three();
        assert!(lifted.lift(1));
        assert_eq!(lifted.duration(), 10 * S, "a lift keeps the length");
        assert_eq!(lifted.at(3 * S), Spot::Gap { before: 1 });
        assert_eq!(
            lifted.at(7 * S),
            Spot::Piece {
                index: 1,
                source_us: 7 * S
            }
        );
        let mut rippled = three();
        assert!(rippled.ripple(1));
        assert_eq!(rippled.duration(), 6 * S);
        assert_eq!(
            rippled.at(3 * S),
            Spot::Piece {
                index: 1,
                source_us: 7 * S
            }
        );
        // Rippling the first piece after a lift: the gap would lead, so it goes.
        let mut both = three();
        assert!(both.lift(1));
        assert!(both.ripple(0));
        assert_eq!(both.pieces.len(), 1);
        assert_eq!(both.pieces[0].gap_us, 0, "no gap before the first piece");
        assert_eq!(both.duration(), 4 * S);
        // A gap can be closed on its own.
        let mut gap = three();
        gap.lift(1);
        assert!(gap.close_gap(1));
        assert_eq!(gap.duration(), 6 * S);
        assert!(!gap.close_gap(1));
    }

    #[test]
    fn the_first_and_last_pieces_leave_no_gap_and_one_piece_stays() {
        let mut e = three();
        assert!(e.lift(0));
        assert_eq!(e.pieces[0].gap_us, 0);
        assert_eq!(e.duration(), 8 * S);
        assert!(e.lift(1));
        assert_eq!(e.duration(), 4 * S, "nothing trails the last piece");
        assert!(!e.lift(0));
        assert!(!e.ripple(0));
        assert_eq!(e.pieces.len(), 1);
    }

    #[test]
    fn in_and_out_trim_the_piece_under_the_playhead() {
        let mut e = three();
        // In at 3 s: the middle piece now starts at source 3 s.
        assert!(e.trim_in(3 * S, grid()));
        assert_eq!(e.pieces[1].from_us, 3 * S);
        assert_eq!(e.duration(), 9 * S);
        // Out 1 s into the middle piece (timeline 3 s): it ends at source 4 s.
        assert!(e.trim_out(3 * S, grid()));
        assert_eq!(e.pieces[1].to_us, 4 * S);
        assert_eq!(e.duration(), 7 * S);
        // At a piece's own start, in changes nothing; out there would leave nothing.
        assert!(!e.trim_in(2 * S, grid()));
        assert!(!e.trim_out(2 * S, grid()));
    }

    #[test]
    fn a_source_time_can_play_twice() {
        let mut e = EditList::new("a.mp4", 10 * S, 0);
        e.pieces.push(Piece {
            gap_us: S,
            from_us: 2 * S,
            to_us: 3 * S,
            ..Default::default()
        });
        assert_eq!(e.timeline_of(2 * S + 5), vec![2 * S + 5, 11 * S + 5]);
        assert!(e.timeline_of(11 * S).is_empty());
        assert_eq!(e.edges(), vec![0, 10 * S, 11 * S, 12 * S]);
    }

    #[test]
    fn snapping_takes_the_nearest_target_in_reach() {
        let targets = [0, 2 * S, 6 * S];
        assert_eq!(snap(2 * S + 100, &targets, 1000), 2 * S);
        assert_eq!(snap(2 * S + 5000, &targets, 1000), 2 * S + 5000);
        assert_eq!(snap(4 * S, &targets, 3 * S), 2 * S, "the nearer of two");
    }

    #[test]
    fn tracks_crop_webcam_and_markers() {
        let mut e = EditList::new("a.mp4", 10 * S, 2);
        assert!(!e.set_track(0, TrackEdit::default()));
        assert!(e.set_track(
            1,
            TrackEdit {
                on: false,
                volume: 9.0
            }
        ));
        assert_eq!(
            e.track(1),
            TrackEdit {
                on: false,
                volume: VOLUME_MAX
            }
        );
        assert!(
            !e.set_track(
                0,
                TrackEdit {
                    on: true,
                    volume: f32::NAN
                }
            ),
            "NaN is as recorded"
        );
        let key = CropKey::framed(Aspect::Tall, (2560, 1440), 1.0, (0.5, 0.5));
        assert!(e.set_crop(Some(key)));
        assert!(!e.set_crop(Some(key)));
        assert_eq!(e.crop(), Some(key));
        assert!(e.set_webcam(true));
        assert!(!e.set_webcam(true));
        assert!(e.toggle_marker(S + 3, grid()));
        assert_eq!(e.markers, vec![S]);
        assert!(
            e.toggle_marker(S + 6_000, grid()),
            "within half a frame: removed"
        );
        assert!(e.markers.is_empty());
        assert!(!e.is_untouched(10 * S));
    }

    /// The pixel columns or rows at each side that `bars` of them are, as
    /// [`crate::media::Bgra::bars`] gives them.
    fn bars(px: u32, of: u32) -> f64 {
        f64::from(px) / f64::from(of)
    }

    #[test]
    fn a_squeezed_picture_is_offered_16_9_and_no_other() {
        let of = |x: f64, y: f64, frame| {
            let mut e = EditList::new("a.mp4", 1_000_000, 1);
            if !Stretch::squeezed((x, y), frame) {
                return None;
            }
            assert!(e.set_stretch(Stretch::over((x, y), frame, Fill::WIDE)));
            Some((e.cut(frame).expect("a part"), e.frame(frame)))
        };
        // 4:3 and 16:10 between bars in a 16:9 clip, at its full size.
        let wide = (2560, 1440);
        let out = ((320, 0, 1920, 1440), wide);
        assert_eq!(of(bars(320, 2560), 0.0, wide), Some((out, wide)));
        let out = ((128, 0, 2304, 1440), wide);
        assert_eq!(of(bars(128, 2560), 0.0, wide), Some((out, wide)));
        // 4:3 and 5:4 from edge to edge: widened, no line lost.
        let out = ((0, 0, 1280, 960), (1706, 960));
        assert_eq!(of(0.0, 0.0, (1280, 960)), Some((out, (1706, 960))));
        let out = ((0, 0, 1280, 1024), (1820, 1024));
        assert_eq!(of(0.0, 0.0, (1280, 1024)), Some((out, (1820, 1024))));
        // 16:9 with bars above and below.
        let out = ((0, 120, 1280, 720), (1280, 720));
        assert_eq!(
            of(0.0, bars(120, 960), (1280, 960)),
            Some((out, (1280, 720)))
        );
        // 16:9 already, wider, upright, and all dark.
        assert_eq!(of(0.0, 0.0, (1920, 1080)), None);
        assert_eq!(of(0.0, 0.0, (1366, 768)), None);
        assert_eq!(of(0.0, 0.0, (3440, 1440)), None);
        assert_eq!(of(0.0, 0.0, (1080, 1920)), None);
        assert_eq!(of(bars(900, 2560), 0.0, wide), None);
        assert_eq!(of(0.5, 0.5, wide), None);
        assert_eq!(of(0.0, 0.0, (0, 0)), None);
    }

    #[test]
    fn any_picture_is_stretched_to_the_shape_or_size_asked_for() {
        let to = |bars, frame, text: &str| {
            let to = Fill::parse(text).expect("a shape or a size");
            Stretch::over(bars, frame, to).map(|s| (s.part.pixels(frame), s.frame(frame)))
        };
        let (hd, none) = ((1920, 1080), (0.0, 0.0));
        let whole = (0, 0, 1920, 1080);
        assert_eq!(to(none, hd, "21:9"), Some((whole, (2520, 1080))));
        assert_eq!(to(none, hd, "4:3"), Some((whole, (1920, 1440))));
        assert_eq!(to(none, hd, "1280x720"), Some((whole, (1280, 720))));
        // What it is already.
        assert_eq!(to(none, hd, "16:9"), None);
        assert_eq!(to(none, hd, "1920x1080"), None);
        // Its bars go whatever it becomes.
        let middle = (320, 0, 1920, 1440);
        let side = (bars(320, 2560), 0.0);
        assert_eq!(to(side, (2560, 1440), "21:9"), Some((middle, (3360, 1440))));
        // No longer than an encoder takes, unless the clip is.
        assert_eq!(
            to(none, (2560, 1440), "32:9").map(|t| t.1),
            Some((4096, 1152))
        );
        assert_eq!(
            to(none, (5120, 1440), "16:9").map(|t| t.1),
            Some((5120, 2880))
        );
        // A clip too dark to measure keeps all of its picture.
        assert_eq!(to((0.5, 0.5), hd, "21:9"), Some((whole, (2520, 1080))));
    }

    #[test]
    fn a_shape_or_a_size_is_read_as_typed() {
        for (text, want, shown) in [
            ("16:9", Fill::WIDE, "16:9"),
            (" 21 : 9 ", Fill::Shape(21, 9), "21:9"),
            ("32x9", Fill::Shape(32, 9), "32:9"),
            ("2.35:1", Fill::Shape(235, 100), "2.35:1"),
            ("1920x1080", Fill::Size(1920, 1080), "1920x1080"),
            ("1921 X 1081", Fill::Size(1920, 1080), "1920x1080"),
            ("2560:1080", Fill::Shape(2560, 1080), "2560:1080"),
        ] {
            assert_eq!(Fill::parse(text), Some(want), "{text}");
            assert_eq!(want.to_string(), shown);
            assert_eq!(Fill::parse(shown), Some(want), "{shown} reads back");
        }
        for text in [
            "", "16", "16:9:1", "wide", "0:9", "16:0", "-4:3", "99:1", "9000x100", "nan:1",
            "inf:1", "1e9x1e9",
        ] {
            assert_eq!(Fill::parse(text), None, "{text}");
        }
    }

    #[test]
    fn a_crop_is_of_the_stretched_picture_and_the_webcam_is_never_stretched() {
        let clip = (2560, 1440);
        let mut e = EditList::new("a.mp4", 1_000_000, 1);
        assert_eq!(e.cut(clip), None);
        e.set_stretch(Stretch::over((0.125, 0.0), clip, Fill::WIDE));
        e.set_crop(Some(CropKey::framed(Aspect::Square, clip, 1.0, (0.0, 0.5))));
        // A square of it comes from a part as much narrower as the game was.
        let (part, size) = e.cut(clip).expect("a part");
        assert_eq!((part, size), ((320, 0, 1080, 1440), (1440, 1440)));
        e.set_webcam(true);
        assert_eq!(e.frame((640, 480)), (640, 480));
        assert_eq!(e.cut((640, 480)).map(|(_, size)| size), Some((360, 480)));
        e.set_webcam(false);
        e.set_crop(None);
        assert!(e.set_stretch(None));
        assert_eq!(e.cut(clip), None);
    }

    #[test]
    fn crops_keep_their_shape_inside_the_frame_in_even_pixels() {
        let frame = (2560, 1440);
        let tall = CropKey::framed(Aspect::Tall, frame, 1.0, (0.5, 0.5));
        assert_eq!(tall.pixels(frame), (876, 0, 810, 1440));
        assert_eq!(Aspect::of(&tall, frame), Some(Aspect::Tall));
        assert!((tall.zoom(frame) - 1.0).abs() < 1e-9);
        // Pushed past the edge: kept inside.
        let left = CropKey::framed(Aspect::Square, frame, 2.0, (0.0, 0.0));
        let (x, y, w, h) = left.pixels(frame);
        assert_eq!((x, y, w, h), (0, 0, 720, 720));
        assert!((left.zoom(frame) - 2.0).abs() < 1e-9);
        assert_eq!(Aspect::of(&left, frame), Some(Aspect::Square));
        // Zoom stops where a side would go under the minimum.
        let close = CropKey::framed(Aspect::Wide, frame, 1000.0, (0.5, 0.5));
        let (_, _, w, h) = close.pixels(frame);
        assert!(w >= CROP_MIN_PX && h >= CROP_MIN_PX, "{w}x{h}");
        let wide = CropKey::framed(Aspect::Wide, frame, 1.0, (0.3, 0.9));
        assert_eq!(wide.pixels(frame), (0, 0, 2560, 1440));
    }

    #[test]
    fn a_gap_is_never_longer_than_the_clip_at_its_slowest() {
        // A damaged or hand-edited list: a day of black in a 10 s clip.
        let day = 86_400 * S;
        let piece = |gap_us, from_us, to_us| Piece {
            gap_us,
            from_us,
            to_us,
            ..Default::default()
        };
        let mut e = EditList {
            pieces: vec![piece(0, 0, 2 * S), piece(day, 4 * S, 6 * S)],
            ..EditList::default()
        };
        e.tidy_to(Some(10 * S));
        // Every piece removed, at a quarter speed, leaves 40 s at most.
        let slowest = 10 * S * 100 / u64::from(SPEED_MIN);
        assert_eq!(e.pieces[1].gap_us, slowest);
        // One the editor could make stays as it is.
        let mut kept = EditList {
            pieces: vec![piece(0, 0, 2 * S), piece(3 * S, 4 * S, 6 * S)],
            ..EditList::default()
        };
        kept.tidy_to(Some(10 * S));
        assert_eq!(kept.pieces[1].gap_us, 3 * S);
    }

    #[test]
    fn tidy_drops_empty_pieces_and_clamps_to_the_source() {
        let mut e = EditList {
            pieces: vec![
                Piece {
                    gap_us: 5,
                    from_us: 0,
                    to_us: 2 * S,
                    ..Default::default()
                },
                Piece {
                    gap_us: 0,
                    from_us: 4 * S,
                    to_us: 4 * S,
                    ..Default::default()
                },
                Piece {
                    gap_us: S,
                    from_us: 8 * S,
                    to_us: 12 * S,
                    ..Default::default()
                },
            ],
            markers: vec![3, 1, 3],
            ..EditList::default()
        };
        e.tidy_to(Some(10 * S));
        assert_eq!(e.pieces.len(), 2);
        assert_eq!(e.pieces[0].gap_us, 0);
        assert_eq!(
            e.pieces[1],
            Piece {
                gap_us: S,
                from_us: 8 * S,
                to_us: 10 * S,
                ..Default::default()
            }
        );
        assert_eq!(e.markers, vec![1, 3]);
    }

    #[test]
    fn undo_and_redo_restore_every_state_exactly() {
        let start = EditList::new("a.mp4", 10 * S, 2);
        let mut h = History::new(start.clone());
        let mut states = vec![start];
        let mut e = h.now().clone();
        e.razor(2 * S, grid());
        assert!(h.push(e.clone()));
        states.push(e.clone());
        e.lift(0);
        h.push(e.clone());
        states.push(e.clone());
        // A drag is one step, however many moves it makes.
        e.set_track(
            1,
            TrackEdit {
                on: true,
                volume: 0.5,
            },
        );
        h.push(e.clone());
        for v in [0.4, 0.3, 0.2] {
            e.set_track(
                1,
                TrackEdit {
                    on: true,
                    volume: v,
                },
            );
            h.amend(e.clone());
        }
        states.push(e.clone());
        assert!(!h.push(e.clone()), "the same state is no step");
        for want in states.iter().rev().skip(1) {
            assert!(h.undo());
            assert_eq!(h.now(), want);
        }
        assert!(!h.undo());
        for want in states.iter().skip(1) {
            assert!(h.redo());
            assert_eq!(h.now(), want);
        }
        assert!(!h.redo());
        // A new step after undo drops what could have been redone.
        h.undo();
        let mut other = h.now().clone();
        other.set_webcam(true);
        h.push(other);
        assert!(!h.can_redo());
    }

    #[test]
    fn writes_and_reads_back() {
        let mut e = three();
        e.lift(1);
        e.set_crop(Some(CropKey::framed(
            Aspect::Square,
            (1920, 1080),
            1.5,
            (0.4, 0.6),
        )));
        e.toggle_marker(5 * S, grid());
        let text = to_text(&e).unwrap();
        assert!(text.starts_with("{\n  \"version\": 5"), "{text}");
        let back = load::<EditList>(&text).unwrap();
        assert_eq!(back.value, e);
        assert!(back.unknown_keys.is_empty());
        assert_eq!(
            file_name("2026-12-01_05-21-55"),
            "2026-12-01_05-21-55.edit.json"
        );
    }
}
