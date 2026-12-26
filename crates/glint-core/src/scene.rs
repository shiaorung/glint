//! The Studio scene: what a clip shows, as data.
//!
//! A scene is a list of sources, back to front. Each source is placed without
//! reference to a resolution: an anchor (one of nine), an offset inward from the
//! anchored edges and a height, both in frame heights. A margin is therefore the same
//! number of pixels on both axes, and one scene works at any output size. A source's
//! width follows its own aspect after its crop.
//!
//! [`layers`] turns a scene into pixel rectangles for one frame size. It is the one
//! place this math lives: the service's compositor draws the clip from it, and
//! Studio's preview draws the same layers, so the preview is the clip.

use serde::{Deserialize, Serialize};
use std::time::Duration;

use crate::config::finite_in;

/// What a source shows.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    /// The captured game.
    #[default]
    Game,
    /// The camera (`webcam.device` in the config).
    Webcam,
    /// An image file. One with several frames (GIF, WebP, APNG) animates.
    Image,
    /// A whole display, captured as the game is: by Windows Graphics Capture,
    /// no hooks.
    Display,
    /// An app's window, named by its executable: its largest window, captured
    /// as the game is.
    Window,
    /// A solid color, the frame's shape.
    Color,
    /// Words, in the source's color, shaped as they are written.
    Text,
    /// A folder's pictures, one after another, each fading into the next.
    Slideshow,
    /// A video file, played from its start each time it shows, round again
    /// at its end.
    Video,
    /// A video capture device: a camera or capture card, named by its friendly
    /// name, captured beside the game.
    Device,
}

/// Which point of the frame a source is placed against.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Anchor {
    /// Top-left corner.
    TopLeft,
    /// Middle of the top edge.
    Top,
    /// Top-right corner.
    TopRight,
    /// Middle of the left edge.
    Left,
    /// Center.
    #[default]
    Center,
    /// Middle of the right edge.
    Right,
    /// Bottom-left corner.
    BottomLeft,
    /// Middle of the bottom edge.
    Bottom,
    /// Bottom-right corner.
    BottomRight,
}

impl Anchor {
    /// Every anchor, row by row.
    pub const ALL: [Anchor; 9] = [
        Anchor::TopLeft,
        Anchor::Top,
        Anchor::TopRight,
        Anchor::Left,
        Anchor::Center,
        Anchor::Right,
        Anchor::BottomLeft,
        Anchor::Bottom,
        Anchor::BottomRight,
    ];

    /// Horizontal and vertical side: -1 left or top, 0 center, 1 right or bottom.
    pub fn sides(self) -> (i8, i8) {
        let index = Self::ALL.iter().position(|a| *a == self).unwrap_or(4);
        let index = i8::try_from(index).unwrap_or(4);
        (index % 3 - 1, index / 3 - 1)
    }

    /// The anchor on these sides; out-of-range sides are clamped.
    pub fn from_sides(h: i8, v: i8) -> Self {
        let h = usize::try_from(h.clamp(-1, 1) + 1).unwrap_or(1);
        let v = usize::try_from(v.clamp(-1, 1) + 1).unwrap_or(1);
        Self::ALL[v * 3 + h]
    }
}

/// Where a source sits and how big it is.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Placement {
    /// The point it is placed against.
    pub anchor: Anchor,
    /// Horizontal offset in frame heights: inward from the anchored edge, or right of
    /// center for a centered anchor.
    pub x: f32,
    /// Vertical offset in frame heights: inward from the anchored edge, or below
    /// center for a centered anchor.
    pub y: f32,
    /// Height in frame heights.
    pub height: f32,
    /// Width in frame heights, for a source in a bounding box: the
    /// box's own. Without one the width follows the picture's shape, and this only
    /// remembers the last.
    pub width: f32,
}

impl Default for Placement {
    fn default() -> Self {
        Self {
            anchor: Anchor::Center,
            x: 0.0,
            y: 0.0,
            height: 1.0,
            width: 0.0,
        }
    }
}

/// A rectangle in pixels, origin top-left.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct PxRect {
    /// Left edge.
    pub x: f32,
    /// Top edge.
    pub y: f32,
    /// Width.
    pub w: f32,
    /// Height.
    pub h: f32,
}

impl PxRect {
    /// A rectangle from its left, top, width and height.
    pub const fn new(x: f32, y: f32, w: f32, h: f32) -> Self {
        Self { x, y, w, h }
    }

    /// Right edge.
    pub fn right(&self) -> f32 {
        self.x + self.w
    }

    /// Bottom edge.
    pub fn bottom(&self) -> f32 {
        self.y + self.h
    }

    /// Center point.
    pub fn center(&self) -> (f32, f32) {
        (self.x + self.w / 2.0, self.y + self.h / 2.0)
    }

    /// Whether `(x, y)` is inside.
    pub fn contains(&self, x: f32, y: f32) -> bool {
        x >= self.x && x < self.right() && y >= self.y && y < self.bottom()
    }
}

/// The safe margin inside the frame's edges, in frame heights: where the camera sits
/// by default, and one of Studio's snap lines.
pub const SAFE_MARGIN: f32 = 0.03;

/// Smallest and largest height a source may have, in frame heights.
pub const HEIGHT_RANGE: (f32, f32) = (0.02, 4.0);
/// Most of any side a crop may remove.
pub const CROP_MAX: f32 = 0.45;
/// Widest border, in frame heights.
pub const BORDER_MAX: f32 = 0.05;

impl Placement {
    /// The pixel rectangle in a `frame` of (width, height) for a source of `aspect`
    /// (width over height).
    pub fn rect(&self, frame: (f32, f32), aspect: f32) -> PxRect {
        let (fw, fh) = frame;
        let h = self.height.clamp(HEIGHT_RANGE.0, HEIGHT_RANGE.1) * fh;
        let w = h * aspect.max(0.01);
        let (sh, sv) = self.anchor.sides();
        // A damaged profile's far-off source draws out of sight, not at infinity.
        let offset = |v: f32| finite_in(v, (-OFFSET_MAX, OFFSET_MAX), 0.0) * fh;
        let (dx, dy) = (offset(self.x), offset(self.y));
        let x = match sh {
            -1 => dx,
            1 => fw - w - dx,
            _ => (fw - w) / 2.0 + dx,
        };
        let y = match sv {
            -1 => dy,
            1 => fh - h - dy,
            _ => (fh - h) / 2.0 + dy,
        };
        PxRect::new(x, y, w, h)
    }

    /// The box a source of `aspect` sits in with `bounds`: the picture's own
    /// shape without a bounding box, else the placement's width by its height.
    pub fn boxed(&self, frame: (f32, f32), aspect: f32, bounds: Bounds) -> PxRect {
        if bounds == Bounds::None || self.width <= 0.0 {
            return self.rect(frame, aspect);
        }
        let height = self.height.clamp(HEIGHT_RANGE.0, HEIGHT_RANGE.1);
        let width = self.width.clamp(HEIGHT_RANGE.0, WIDTH_MAX);
        self.rect(frame, width / height)
    }

    /// The placement that puts a source at `rect` in `frame`, held by `anchor`.
    pub fn from_rect(rect: PxRect, frame: (f32, f32), anchor: Anchor) -> Self {
        let (fw, fh) = frame;
        let fh = fh.max(1.0);
        let (sh, sv) = anchor.sides();
        let x = match sh {
            -1 => rect.x,
            1 => fw - rect.right(),
            _ => rect.center().0 - fw / 2.0,
        } / fh;
        let y = match sv {
            -1 => rect.y,
            1 => fh - rect.bottom(),
            _ => rect.center().1 - fh / 2.0,
        } / fh;
        // A rect from a far-off placement (a damaged file's) can be infinite:
        // what is kept stays finite, so the profile it is saved in loads again,
        // and a source with nowhere to be comes back to its anchor.
        let offset = |v: f32| finite_in(v, (-OFFSET_MAX, OFFSET_MAX), 0.0);
        Self {
            anchor,
            x: offset(x),
            y: offset(y),
            height: finite_in(rect.h / fh, HEIGHT_RANGE, 1.0),
            width: finite_in(rect.w / fh, (0.0, WIDTH_MAX), 0.0),
        }
    }

    /// The anchor a source at `rect` belongs to: the third of the frame its center
    /// falls in, on each axis. Dropping a source re-anchors it, so it keeps its
    /// corner when the output size changes.
    pub fn nearest_anchor(rect: PxRect, frame: (f32, f32)) -> Anchor {
        let (cx, cy) = rect.center();
        let side = |c: f32, len: f32| -> i8 {
            if c < len / 3.0 {
                -1
            } else if c > len * 2.0 / 3.0 {
                1
            } else {
                0
            }
        };
        Anchor::from_sides(side(cx, frame.0), side(cy, frame.1))
    }
}

/// Widest a bounding box gets, in frame heights: a 32:9 frame and a little over.
pub const WIDTH_MAX: f32 = 8.0;

/// Farthest a source sits from its anchor, in frame heights: past the widest
/// frame by the widest source, out of sight.
const OFFSET_MAX: f32 = 2.0 * WIDTH_MAX;

/// How a picture fills its box.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Bounds {
    /// No box: the source is the picture's shape.
    #[default]
    None,
    /// As large as fits inside the box, its shape kept.
    Fit,
    /// As small as covers the box, its shape kept; what is past the box is cut.
    Fill,
    /// The box's shape exactly, stretched.
    Stretch,
    /// As wide as the box, its shape kept; what is past the box is cut.
    Width,
    /// As tall as the box, its shape kept; what is past the box is cut.
    Height,
}

impl Bounds {
    /// Every way, in the order they are offered.
    pub const ALL: [Bounds; 6] = [
        Bounds::None,
        Bounds::Fit,
        Bounds::Fill,
        Bounds::Stretch,
        Bounds::Width,
        Bounds::Height,
    ];
}

/// How a source turns, mirrors and fills its box, and whether it is held still.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Transform {
    /// Degrees clockwise about the box's center, -180 to 180.
    pub rotation: f32,
    /// Mirrored left to right.
    pub flip_x: bool,
    /// Mirrored top to bottom.
    pub flip_y: bool,
    /// How the picture fills its box.
    pub bounds: Bounds,
    /// Where the picture sits in its box when it does not fill it, or which part
    /// of it is kept when it is cut.
    pub align: Anchor,
    /// Held where it is: the canvas and the keys do not move, size or turn it.
    pub locked: bool,
}

impl Transform {
    /// The rotation, -180 (exclusive) to 180 degrees.
    pub fn degrees(&self) -> f32 {
        wrap_degrees(self.rotation)
    }
}

/// `degrees` brought into -180 (exclusive) to 180.
pub fn wrap_degrees(degrees: f32) -> f32 {
    if !degrees.is_finite() {
        return 0.0;
    }
    let d = degrees.rem_euclid(360.0);
    if d > 180.0 { d - 360.0 } else { d }
}

/// Where a picture of `aspect` lands in `boxed` with `bounds`, held by `align`, and
/// what of it shows: the part inside the box, and that part's share of the picture
/// on each axis (left, top, right, bottom, 0 to 1).
pub fn fit_in(boxed: PxRect, aspect: f32, bounds: Bounds, align: Anchor) -> (PxRect, [f32; 4]) {
    let aspect = aspect.max(0.01);
    let (bw, bh) = (boxed.w.max(0.0), boxed.h.max(0.0));
    let (w, h) = match bounds {
        Bounds::None | Bounds::Stretch => (bw, bh),
        Bounds::Fit => {
            let h = bh.min(bw / aspect);
            (h * aspect, h)
        }
        Bounds::Fill => {
            let h = bh.max(bw / aspect);
            (h * aspect, h)
        }
        Bounds::Width => (bw, bw / aspect),
        Bounds::Height => (bh * aspect, bh),
    };
    let (sh, sv) = align.sides();
    let at = |side: i8, start: f32, room: f32, len: f32| match side {
        -1 => start,
        1 => start + room - len,
        _ => start + (room - len) / 2.0,
    };
    let content = PxRect::new(at(sh, boxed.x, bw, w), at(sv, boxed.y, bh, h), w, h);
    let left = content.x.max(boxed.x);
    let top = content.y.max(boxed.y);
    let right = content.right().min(boxed.right());
    let bottom = content.bottom().min(boxed.bottom());
    let shown = PxRect::new(left, top, (right - left).max(0.0), (bottom - top).max(0.0));
    let share = |v: f32, start: f32, len: f32| ((v - start) / len.max(1e-6)).clamp(0.0, 1.0);
    (
        shown,
        [
            share(left, content.x, w),
            share(top, content.y, h),
            share(right, content.x, w),
            share(bottom, content.y, h),
        ],
    )
}

/// Fractions of the source image removed from each side.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Crop {
    /// From the left.
    pub left: f32,
    /// From the top.
    pub top: f32,
    /// From the right.
    pub right: f32,
    /// From the bottom.
    pub bottom: f32,
}

/// The outline a source is cut to.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Shape {
    /// Square corners.
    #[default]
    Rect,
    /// Rounded corners.
    Rounded,
    /// A circle. The source is cut square around its center first.
    Circle,
    /// Two opposite corners cut, like Glint's own panels.
    Chamfer,
}

/// A source's outline.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Mask {
    /// Outline.
    pub shape: Shape,
    /// Corner radius or chamfer cut, as a fraction of the shorter side.
    pub radius: f32,
}

/// A line around a source.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Border {
    /// Width in frame heights; 0 for none.
    pub width: f32,
    /// `#RRGGBB` or `#RRGGBBAA`.
    pub color: String,
}

impl Default for Border {
    fn default() -> Self {
        Self {
            width: 0.0,
            color: "#FFFFFF".into(),
        }
    }
}

/// A text source's words and look. Its letters are the source's `color`.
#[derive(Clone, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(default)]
pub struct Text {
    /// The words; each line break starts a line.
    pub words: String,
    /// Bold letters.
    pub bold: bool,
    /// An edge around the letters: dark around light letters, light around dark.
    pub outline: bool,
    /// A shadow under the letters, down and to the right.
    pub shadow: bool,
}

/// A slideshow's pace and order. Its folder is the source's `path`.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(default)]
pub struct Slides {
    /// How long each picture shows, ms, its fade into the next included.
    pub every_ms: u32,
    /// In a shuffled order, a new one each time round.
    pub shuffle: bool,
}

impl Default for Slides {
    fn default() -> Self {
        Self {
            every_ms: 5000,
            shuffle: false,
        }
    }
}

impl Slides {
    /// How long each picture shows: its pace, never under [`SLIDE_LEAST`].
    pub fn every(&self) -> Duration {
        Duration::from_millis(u64::from(self.every_ms)).max(SLIDE_LEAST)
    }
}

/// A slideshow's place in time: when it started, or last changed pace, and the
/// picture it was at then.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ShowClock {
    /// When it started, or last changed pace.
    pub since: crate::clock::Timestamp,
    /// Its place in the show then, in pictures.
    pub slot: u64,
}

impl ShowClock {
    /// A show starting at `now`, at its first picture.
    pub fn new(now: crate::clock::Timestamp) -> Self {
        Self {
            since: now,
            slot: 0,
        }
    }

    /// How far into its show it is at `now`, at `slides`'s pace.
    pub fn elapsed(&self, now: crate::clock::Timestamp, slides: &Slides) -> Duration {
        slides.every() * u32::try_from(self.slot).unwrap_or(u32::MAX)
            + now.saturating_since(self.since)
    }

    /// The show at `now`, its pace changed from `was`: the picture shown stays, its
    /// time starting again.
    pub fn repaced(&self, now: crate::clock::Timestamp, was: &Slides) -> Self {
        let slot = self.elapsed(now, was).as_nanos() / was.every().as_nanos();
        Self {
            since: now,
            slot: u64::try_from(slot).unwrap_or(u64::MAX),
        }
    }
}

/// The longest a slideshow's pictures take to fade one into the next.
pub const SLIDE_FADE: Duration = Duration::from_millis(600);
/// The shortest a slideshow shows each picture.
pub const SLIDE_LEAST: Duration = Duration::from_secs(1);

/// Where a slideshow is at a moment.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SlideAt {
    /// The picture shown, by its place in the folder's list.
    pub shown: usize,
    /// The picture after it.
    pub next: usize,
    /// How far the fade into `next` has gone: 0 before it starts, toward 1.
    pub fade: f32,
    /// How long until this changes: until the fade starts, zero while it runs.
    /// `None` for a single picture, which never changes.
    pub due: Option<Duration>,
}

/// Whether a file named `name` shows in a slideshow: a picture Glint reads.
pub fn is_slide(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    [".png", ".jpg", ".jpeg", ".gif", ".webp"]
        .iter()
        .any(|e| lower.ends_with(e))
}

/// A slideshow's pictures among a folder's file names, in the order they show: by
/// name, case aside.
pub fn slides_of(mut names: Vec<String>) -> Vec<String> {
    names.retain(|n| is_slide(n));
    names.sort_by(|a, b| {
        a.to_lowercase()
            .cmp(&b.to_lowercase())
            .then_with(|| a.cmp(b))
    });
    names
}

/// The picture at `position` in a show of `count` going round and round: in the
/// folder's order, or each round shuffled by its own seed (from 3 pictures: with 2,
/// a shuffle could only repeat one), never opening with the one the last round
/// ended on.
fn slide_order(position: u64, count: usize, shuffle: bool, seed: u64) -> usize {
    let n = count as u64;
    let (round, place) = (position / n, (position % n) as usize);
    if !shuffle || count < 3 {
        return place;
    }
    let order = |round: u64| permutation(count, seed ^ round.wrapping_mul(0x9E37_79B9_7F4A_7C15));
    let mut this = order(round);
    // Swapping the first two leaves the last (from 3 pictures), so the round before
    // ends as its own order says.
    if round > 0 && order(round - 1)[count - 1] == this[0] {
        this.swap(0, 1);
    }
    this[place]
}

/// `0..count` shuffled by `seed` (Fisher-Yates over SplitMix64): the same order in
/// every process and build.
fn permutation(count: usize, seed: u64) -> Vec<usize> {
    let mut order: Vec<usize> = (0..count).collect();
    let mut state = seed;
    for i in (1..count).rev() {
        state = state.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = state;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^= z >> 31;
        order.swap(i, (z % (i as u64 + 1)) as usize);
    }
    order
}

/// One thing in the scene.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Source {
    /// What it shows.
    pub kind: Kind,
    /// The image file, for [`Kind::Image`]; the folder of pictures, for
    /// [`Kind::Slideshow`]; the video file, for [`Kind::Video`]. Empty otherwise.
    pub path: String,
    /// What it captures, for a source that captures something chosen: a display's
    /// device name (`\\.\DISPLAY1`) for [`Kind::Display`], empty for the main
    /// display; an executable (`Discord.exe`) for [`Kind::Window`]. Empty otherwise.
    pub target: String,
    /// `#RRGGBB`: the fill, for [`Kind::Color`] and the letters of [`Kind::Text`].
    /// Empty otherwise.
    pub color: String,
    /// The words and their look, for [`Kind::Text`]. Empty otherwise.
    pub text: Text,
    /// The pace and order of [`Kind::Slideshow`]'s pictures. The default otherwise.
    pub slides: Slides,
    /// Where it sits.
    pub placement: Placement,
    /// What is cut from its edges.
    pub crop: Crop,
    /// Its outline.
    pub mask: Mask,
    /// A line around it.
    pub border: Border,
    /// 0 to 1.
    pub opacity: f32,
    /// Hidden sources stay in the scene but are not drawn.
    pub visible: bool,
    /// How it turns, mirrors and fills its box, and whether it is held.
    pub transform: Transform,
}

impl Default for Source {
    fn default() -> Self {
        Self::game()
    }
}

impl Source {
    /// Each of its numbers that is not finite takes its default: no file holds
    /// one and loads again.
    pub(crate) fn make_finite(&mut self) {
        let d = Source::default();
        let fix = |v: &mut f32, default: f32| *v = finite_in(*v, (f32::MIN, f32::MAX), default);
        fix(&mut self.opacity, d.opacity);
        fix(&mut self.placement.x, d.placement.x);
        fix(&mut self.placement.y, d.placement.y);
        fix(&mut self.placement.height, d.placement.height);
        fix(&mut self.placement.width, d.placement.width);
        fix(&mut self.crop.left, d.crop.left);
        fix(&mut self.crop.top, d.crop.top);
        fix(&mut self.crop.right, d.crop.right);
        fix(&mut self.crop.bottom, d.crop.bottom);
        fix(&mut self.mask.radius, d.mask.radius);
        fix(&mut self.border.width, d.border.width);
        fix(&mut self.transform.rotation, d.transform.rotation);
    }

    /// The game, filling the frame.
    pub fn game() -> Self {
        Self {
            kind: Kind::Game,
            path: String::new(),
            target: String::new(),
            color: String::new(),
            text: Text::default(),
            slides: Slides::default(),
            placement: Placement::default(),
            crop: Crop::default(),
            mask: Mask::default(),
            border: Border::default(),
            opacity: 1.0,
            visible: true,
            transform: Transform::default(),
        }
    }

    /// The camera, a quarter of the frame high, rounded, in the bottom-right corner.
    pub fn webcam() -> Self {
        Self {
            kind: Kind::Webcam,
            placement: Placement {
                anchor: Anchor::BottomRight,
                x: SAFE_MARGIN,
                y: SAFE_MARGIN,
                height: 0.25,
                width: 0.0,
            },
            mask: Mask {
                shape: Shape::Rounded,
                radius: 0.08,
            },
            ..Self::game()
        }
    }

    /// The display named `target` (empty: the main display), filling the frame as
    /// the game does.
    pub fn display(target: impl Into<String>) -> Self {
        Self {
            kind: Kind::Display,
            target: target.into(),
            ..Self::game()
        }
    }

    /// A `kind` of source, centered, half the frame high.
    fn centered_half(kind: Kind) -> Self {
        Self {
            kind,
            placement: Placement {
                height: 0.5,
                ..Placement::default()
            },
            ..Self::game()
        }
    }

    /// A solid `color` (`#RRGGBB`), filling the frame.
    pub fn color(color: impl Into<String>) -> Self {
        Self {
            kind: Kind::Color,
            color: color.into(),
            ..Self::game()
        }
    }

    /// `words` in white with a shadow, centered, a tenth of the frame high: a title
    /// that reads over any game.
    pub fn text(words: impl Into<String>) -> Self {
        Self {
            kind: Kind::Text,
            color: "#FFFFFF".into(),
            text: Text {
                words: words.into(),
                shadow: true,
                ..Text::default()
            },
            placement: Placement {
                height: 0.1,
                ..Placement::default()
            },
            ..Self::game()
        }
    }

    /// Where a text source's drawn words are kept among the images, by what they
    /// say and how they look: never a file's path. Its size is not part of it, so a
    /// resized text keeps showing while it is drawn again. `None` for other kinds.
    pub fn text_key(&self) -> Option<String> {
        if self.kind != Kind::Text {
            return None;
        }
        let t = &self.text;
        let flags = [u8::from(t.bold), u8::from(t.outline), u8::from(t.shadow)];
        let hash = fnv1a(
            t.words
                .bytes()
                .chain([0])
                .chain(self.color.bytes())
                .chain(flags),
        );
        Some(format!("\0text:{hash:016x}"))
    }

    /// The pictures in `folder`, one after another, centered, half the frame high.
    pub fn slideshow(folder: impl Into<String>) -> Self {
        Self {
            path: folder.into(),
            ..Self::centered_half(Kind::Slideshow)
        }
    }

    /// Where a slideshow's picture is kept among the images, by its folder: never a
    /// file's path. Its pace and order are not part of it, so a changed one goes on
    /// from the picture it shows. `None` for other kinds, and for a slideshow
    /// without a folder.
    pub fn slides_key(&self) -> Option<String> {
        (self.kind == Kind::Slideshow && !self.path.is_empty())
            .then(|| format!("\0slides:{}", self.path))
    }

    /// Where this slideshow is `elapsed` after it started, over `count` pictures:
    /// each shows for its pace, the last [`SLIDE_FADE`] of it (half of
    /// it, at most) fading into the next. `None` without pictures.
    pub fn slide_at(&self, elapsed: Duration, count: usize) -> Option<SlideAt> {
        match count {
            0 => return None,
            1 => {
                return Some(SlideAt {
                    shown: 0,
                    next: 0,
                    fade: 0.0,
                    due: None,
                });
            }
            _ => {}
        }
        let every = self.slides.every();
        let fade = SLIDE_FADE.min(every / 2);
        let hold = every - fade;
        let slot = (elapsed.as_nanos() / every.as_nanos()) as u64;
        let into = Duration::from_nanos((elapsed.as_nanos() % every.as_nanos()) as u64);
        // The same shuffle in the service and the app.
        let seed = fnv1a(self.path.bytes());
        let order = |position| slide_order(position, count, self.slides.shuffle, seed);
        let (fade, due) = if into >= hold {
            (
                (into - hold).as_secs_f32() / fade.as_secs_f32(),
                Duration::ZERO,
            )
        } else {
            (0.0, hold - into)
        };
        Some(SlideAt {
            shown: order(slot),
            next: order(slot + 1),
            fade: fade.clamp(0.0, 1.0),
            due: Some(due),
        })
    }

    /// The window of the app `exe`, centered, half the frame high.
    pub fn window(exe: impl Into<String>) -> Self {
        Self {
            target: exe.into(),
            ..Self::centered_half(Kind::Window)
        }
    }

    /// What a source captures beside the game, as one key: its kind and target
    /// (`display:` + device name, `window:` + executable). `None` for a source that
    /// captures nothing of its own.
    pub fn capture_key(&self) -> Option<String> {
        match self.kind {
            Kind::Display => Some(format!("display:{}", self.target)),
            Kind::Window => Some(format!("window:{}", self.target.to_ascii_lowercase())),
            // A video is played as a capture is: opened while it shows.
            Kind::Video if !self.path.is_empty() => Some(format!("video:{}", self.path)),
            // A device by its name, as Windows lists it.
            Kind::Device if !self.target.is_empty() => Some(format!("device:{}", self.target)),
            Kind::Device
            | Kind::Game
            | Kind::Webcam
            | Kind::Image
            | Kind::Color
            | Kind::Text
            | Kind::Slideshow
            | Kind::Video => None,
        }
    }

    /// The video capture device named `name`, centered, half the frame high.
    pub fn device(name: impl Into<String>) -> Self {
        Self {
            target: name.into(),
            ..Self::centered_half(Kind::Device)
        }
    }

    /// A video file at `path`, centered, half the frame high.
    pub fn video(path: impl Into<String>) -> Self {
        Self {
            path: path.into(),
            ..Self::centered_half(Kind::Video)
        }
    }

    /// An image at `path`, centered, half the frame high.
    pub fn image(path: impl Into<String>) -> Self {
        Self {
            path: path.into(),
            ..Self::centered_half(Kind::Image)
        }
    }
}

/// FNV-1a of `bytes`: the same hash in every process and build.
fn fnv1a(bytes: impl IntoIterator<Item = u8>) -> u64 {
    bytes.into_iter().fold(0xcbf2_9ce4_8422_2325, |h, b| {
        (h ^ u64::from(b)).wrapping_mul(0x0100_0000_01b3)
    })
}

/// A rectangle of texture coordinates, 0 to 1.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Uv {
    /// Left.
    pub u0: f32,
    /// Top.
    pub v0: f32,
    /// Right.
    pub u1: f32,
    /// Bottom.
    pub v1: f32,
}

impl Uv {
    /// The whole texture.
    pub const FULL: Uv = Uv {
        u0: 0.0,
        v0: 0.0,
        u1: 1.0,
        v1: 1.0,
    };
}

/// One source, ready to draw into a frame.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Layer {
    /// Its index in the scene.
    pub index: usize,
    /// What it shows.
    pub kind: Kind,
    /// Where it lands, in frame pixels.
    pub dest: PxRect,
    /// The part of its texture shown.
    pub uv: Uv,
    /// Outline.
    pub shape: Shape,
    /// Corner radius or chamfer cut, px.
    pub radius: f32,
    /// Border width, px.
    pub border: f32,
    /// Border color, straight RGBA.
    pub border_rgba: [u8; 4],
    /// 0 to 1.
    pub opacity: f32,
    /// Degrees clockwise about its box's center: the layer is drawn at
    /// `dest`, then turned.
    pub rotation: f32,
    /// Its box, unturned, frame pixels: `dest` and any of the box it leaves empty.
    /// Without a bounding box, `dest` itself. What Studio outlines and grabs.
    pub boxed: PxRect,
}

impl Layer {
    /// The cosine and sine of its rotation.
    pub fn turn(&self) -> (f32, f32) {
        let r = self.rotation.to_radians();
        (r.cos(), r.sin())
    }

    /// The point it turns about, frame pixels: its box's center.
    pub fn pivot(&self) -> (f32, f32) {
        self.boxed.center()
    }

    /// `p` in the layer's own unturned frame: where it was before the turn.
    pub fn unturned(&self, p: (f32, f32)) -> (f32, f32) {
        if self.rotation == 0.0 {
            return p;
        }
        let (c, s) = self.turn();
        let pivot = self.pivot();
        let (dx, dy) = (p.0 - pivot.0, p.1 - pivot.1);
        (pivot.0 + dx * c + dy * s, pivot.1 - dx * s + dy * c)
    }

    /// `p` from the layer's unturned frame, turned as it is drawn.
    pub fn turned(&self, p: (f32, f32)) -> (f32, f32) {
        if self.rotation == 0.0 {
            return p;
        }
        let (c, s) = self.turn();
        let pivot = self.pivot();
        let (dx, dy) = (p.0 - pivot.0, p.1 - pivot.1);
        (pivot.0 + dx * c - dy * s, pivot.1 + dx * s + dy * c)
    }

    /// Whether frame point `p` is in its box as drawn (turned).
    pub fn contains(&self, p: (f32, f32)) -> bool {
        let (x, y) = self.unturned(p);
        self.boxed.contains(x, y)
    }

    /// Its box's corners as drawn, clockwise from the top-left.
    pub fn corners(&self) -> [(f32, f32); 4] {
        self.corners_of(self.boxed)
    }

    /// The upright rect its box reaches as drawn: the box itself unless it turns.
    pub fn drawn(&self) -> PxRect {
        let corners = self.corners();
        let (mut lo, mut hi) = (corners[0], corners[0]);
        for (x, y) in corners {
            lo = (lo.0.min(x), lo.1.min(y));
            hi = (hi.0.max(x), hi.1.max(y));
        }
        PxRect::new(lo.0, lo.1, hi.0 - lo.0, hi.1 - lo.1)
    }

    /// The corners of `r`, a rect in its unturned frame, as drawn, clockwise from
    /// the top-left.
    pub fn corners_of(&self, r: PxRect) -> [(f32, f32); 4] {
        [
            (r.x, r.y),
            (r.right(), r.y),
            (r.right(), r.bottom()),
            (r.x, r.bottom()),
        ]
        .map(|p| self.turned(p))
    }
}

/// Parses `#RRGGBB` or `#RRGGBBAA`; anything else is opaque white.
pub fn parse_color(text: &str) -> [u8; 4] {
    let hex = text.trim().trim_start_matches('#');
    let byte = |i: usize| {
        hex.get(i..i + 2)
            .and_then(|b| u8::from_str_radix(b, 16).ok())
    };
    match hex.len() {
        6 => match (byte(0), byte(2), byte(4)) {
            (Some(r), Some(g), Some(b)) => [r, g, b, 255],
            _ => [255; 4],
        },
        8 => match (byte(0), byte(2), byte(4), byte(6)) {
            (Some(r), Some(g), Some(b), Some(a)) => [r, g, b, a],
            _ => [255; 4],
        },
        _ => [255; 4],
    }
}

/// How tall, px, words `height` frame heights high are drawn in a frame
/// `frame_height` px tall: as tall as they show.
pub fn text_px(height: f32, frame_height: u32) -> u32 {
    (height.clamp(0.0, 1.0) * frame_height as f32)
        .round()
        .max(1.0) as u32
}

/// `#RRGGBB` for a hue in degrees (any, wrapped) and a saturation and value, 0 to 1.
pub fn hex_of_hsv(hue: f32, saturation: f32, value: f32) -> String {
    let [r, g, b] = rgb_of_hsv(hue, saturation, value);
    format!("#{r:02X}{g:02X}{b:02X}")
}

/// Red, green and blue bytes for a hue in degrees (any, wrapped) and a saturation
/// and value, 0 to 1.
pub fn rgb_of_hsv(hue: f32, saturation: f32, value: f32) -> [u8; 3] {
    let (s, v) = (saturation.clamp(0.0, 1.0), value.clamp(0.0, 1.0));
    let h = hue.rem_euclid(360.0) / 60.0;
    let c = v * s;
    let x = c * (1.0 - (h % 2.0 - 1.0).abs());
    let (r, g, b) = match h as u32 {
        0 => (c, x, 0.0),
        1 => (x, c, 0.0),
        2 => (0.0, c, x),
        3 => (0.0, x, c),
        4 => (x, 0.0, c),
        _ => (c, 0.0, x),
    };
    let m = v - c;
    let byte = |f: f32| ((f + m) * 255.0).round().clamp(0.0, 255.0) as u8;
    [byte(r), byte(g), byte(b)]
}

/// A color's hue in degrees (0 for a grey), saturation and value, 0 to 1, as
/// [`parse_color`] reads it.
pub fn hsv_of(text: &str) -> (f32, f32, f32) {
    let [r, g, b, _] = parse_color(text).map(|c| f32::from(c) / 255.0);
    let max = r.max(g).max(b);
    let delta = max - r.min(g).min(b);
    let hue = if delta <= 0.0 {
        0.0
    } else if max == r {
        60.0 * ((g - b) / delta).rem_euclid(6.0)
    } else if max == g {
        60.0 * ((b - r) / delta + 2.0)
    } else {
        60.0 * ((r - g) / delta + 4.0)
    };
    let saturation = if max <= 0.0 { 0.0 } else { delta / max };
    (hue, saturation, max)
}

/// The source's texture coordinates and on-screen aspect, from its pixel size, crop
/// and shape.
pub fn crop_of(source: &Source, size: (u32, u32)) -> (Uv, f32) {
    let c = |v: f32| v.clamp(0.0, CROP_MAX);
    let crop = &source.crop;
    let mut uv = Uv {
        u0: c(crop.left),
        v0: c(crop.top),
        u1: 1.0 - c(crop.right),
        v1: 1.0 - c(crop.bottom),
    };
    let pixels = |span: f32, len: u32| span * len.max(1) as f32;
    let (mut w, mut h) = (pixels(uv.u1 - uv.u0, size.0), pixels(uv.v1 - uv.v0, size.1));
    if source.mask.shape == Shape::Circle && (w - h).abs() > f32::EPSILON {
        // Cut square around the crop's center.
        if w > h {
            let trim = (1.0 - h / w) * (uv.u1 - uv.u0) / 2.0;
            uv.u0 += trim;
            uv.u1 -= trim;
            w = h;
        } else {
            let trim = (1.0 - w / h) * (uv.v1 - uv.v0) / 2.0;
            uv.v0 += trim;
            uv.v1 -= trim;
            h = w;
        }
    }
    (uv, w / h.max(1.0))
}

/// Every visible source with content, as layers for a `frame` of (width, height)
/// pixels, back to front. `size_of` gives a source's pixel size, or `None` while it
/// has nothing to show (the camera is off, the image failed to load): such sources
/// are left out.
pub fn layers(
    sources: &[Source],
    frame: (u32, u32),
    size_of: impl Fn(usize, &Source) -> Option<(u32, u32)>,
) -> Vec<Layer> {
    let fsize = (frame.0 as f32, frame.1 as f32);
    sources
        .iter()
        .enumerate()
        .filter(|(_, s)| s.visible && s.opacity > 0.0)
        .filter_map(|(index, source)| {
            let size = size_of(index, source)?;
            if size.0 == 0 || size.1 == 0 {
                return None;
            }
            let (crop, aspect) = crop_of(source, size);
            let t = &source.transform;
            let boxed = source.placement.boxed(fsize, aspect, t.bounds);
            let (dest, [l, top, r, bottom]) = fit_in(boxed, aspect, t.bounds, t.align);
            if dest.w <= 0.0 || dest.h <= 0.0 {
                return None;
            }
            // Mirrored first, then cut to what shows, so a mirrored picture keeps the
            // part its alignment keeps.
            let (u0, u1) = if t.flip_x {
                (crop.u1, crop.u0)
            } else {
                (crop.u0, crop.u1)
            };
            let (v0, v1) = if t.flip_y {
                (crop.v1, crop.v0)
            } else {
                (crop.v0, crop.v1)
            };
            let along = |a: f32, b: f32, k: f32| a + (b - a) * k;
            let uv = Uv {
                u0: along(u0, u1, l),
                v0: along(v0, v1, top),
                u1: along(u0, u1, r),
                v1: along(v0, v1, bottom),
            };
            let short = dest.w.min(dest.h);
            let radius = match source.mask.shape {
                Shape::Rect => 0.0,
                Shape::Circle => short / 2.0,
                Shape::Rounded | Shape::Chamfer => source.mask.radius.clamp(0.0, 0.5) * short,
            };
            Some(Layer {
                index,
                kind: source.kind,
                dest,
                uv,
                shape: source.mask.shape,
                radius,
                border: source.border.width.clamp(0.0, BORDER_MAX) * fsize.1,
                border_rgba: parse_color(&source.border.color),
                opacity: source.opacity.clamp(0.0, 1.0),
                rotation: t.degrees(),
                boxed,
            })
        })
        .collect()
}

/// What `sources` show that is captured beside the game (displays, windows, videos
/// and devices), by [`Source::capture_key`]: each needs its capture running.
pub fn captures_shown(sources: &[Source]) -> std::collections::BTreeSet<String> {
    sources
        .iter()
        .filter(|s| s.visible && s.opacity > 0.0)
        .filter_map(Source::capture_key)
        .collect()
}

/// Whether `sources` show a display: one visible Display source is enough for
/// the scene to be worth capturing with no game running.
pub fn shows_display(sources: &[Source]) -> bool {
    sources
        .iter()
        .any(|s| s.kind == Kind::Display && s.visible && s.opacity > 0.0)
}

/// A capture key's kind and target, as [`Source::capture_key`] made it.
pub fn capture_of(key: &str) -> Option<(Kind, &str)> {
    if let Some(target) = key.strip_prefix("display:") {
        Some((Kind::Display, target))
    } else if let Some(path) = key.strip_prefix("video:") {
        Some((Kind::Video, path))
    } else if let Some(name) = key.strip_prefix("device:") {
        Some((Kind::Device, name))
    } else {
        key.strip_prefix("window:").map(|t| (Kind::Window, t))
    }
}

/// The scene as drawn while the webcam records `camera`: a device source
/// naming that camera shows the webcam's frames, so the camera is opened once.
/// Everything else is as given.
pub fn webcam_shared(sources: &[Source], camera: Option<&str>) -> Vec<Source> {
    sources
        .iter()
        .map(|s| match camera {
            Some(camera) if s.kind == Kind::Device && s.target.eq_ignore_ascii_case(camera) => {
                Source {
                    kind: Kind::Webcam,
                    ..s.clone()
                }
            }
            _ => s.clone(),
        })
        .collect()
}

/// Whether a frame of these layers is the game texture itself: one game
/// layer, uncropped, unmasked, opaque, exactly covering a frame the size of the game.
/// Then no compositing pass runs.
pub fn is_passthrough(layers: &[Layer], frame: (u32, u32), game: (u32, u32)) -> bool {
    let [layer] = layers else {
        return false;
    };
    let near = |a: f32, b: f32| (a - b).abs() < 0.5;
    frame == game
        && layer.kind == Kind::Game
        && layer.rotation == 0.0
        && layer.opacity >= 1.0
        && layer.radius == 0.0
        && layer.border == 0.0
        && layer.uv == Uv::FULL
        && near(layer.dest.x, 0.0)
        && near(layer.dest.y, 0.0)
        && near(layer.dest.w, frame.0 as f32)
        && near(layer.dest.h, frame.1 as f32)
}

#[cfg(test)]
mod tests {
    use super::*;

    const FHD: (u32, u32) = (1920, 1080);
    const QHD: (u32, u32) = (2560, 1440);
    const CAM: (u32, u32) = (1280, 720);

    #[test]
    fn a_far_off_source_draws_out_of_sight_not_at_infinity() {
        let frame = (1920.0, 1080.0);
        for anchor in Anchor::ALL {
            for (x, y) in [(f32::MAX, -f32::MAX), (f32::NAN, 1e30), (0.1, 0.2)] {
                let p = Placement {
                    anchor,
                    x,
                    y,
                    ..Placement::default()
                };
                let r = p.rect(frame, 16.0 / 9.0);
                let reach = (OFFSET_MAX + 1.0) * frame.1 + frame.0;
                assert!(
                    [r.x, r.y, r.w, r.h]
                        .iter()
                        .all(|v| v.is_finite() && v.abs() <= reach),
                    "{p:?}: {r:?}"
                );
            }
        }
    }

    fn sizes(game: (u32, u32)) -> impl Fn(usize, &Source) -> Option<(u32, u32)> {
        move |_, s| match s.kind {
            Kind::Game => Some(game),
            Kind::Webcam => Some(CAM),
            Kind::Image
            | Kind::Display
            | Kind::Window
            | Kind::Color
            | Kind::Text
            | Kind::Slideshow
            | Kind::Video
            | Kind::Device => None,
        }
    }

    #[test]
    fn a_video_is_captured_while_it_shows_by_its_path() {
        let clip = Source::video(r"C:\Videos\Intro.mp4");
        let key = clip.capture_key().expect("a video plays as a capture");
        assert_eq!(
            capture_of(&key),
            Some((Kind::Video, r"C:\Videos\Intro.mp4"))
        );
        let mut hidden = clip.clone();
        hidden.visible = false;
        assert!(captures_shown(&[clip]).contains(&key));
        assert!(
            captures_shown(&[hidden]).is_empty(),
            "hidden: closed, so it starts over"
        );
        assert_eq!(Source::video("").capture_key(), None);
    }

    #[test]
    fn a_device_is_captured_by_its_name_unless_the_webcam_records_it() {
        let card = Source::device("Cam Link 4K");
        let key = card.capture_key().expect("a device is a capture");
        assert_eq!(capture_of(&key), Some((Kind::Device, "Cam Link 4K")));
        assert_eq!(Source::device("").capture_key(), None);
        let scene = [Source::game(), card.clone(), Source::device("USB Camera")];
        assert_eq!(webcam_shared(&scene, None), scene);
        // The webcam's camera, named without case: drawn from the webcam's frames,
        // placed where the device was.
        let shared = webcam_shared(&scene, Some("usb camera"));
        assert_eq!(shared[1], card);
        assert_eq!(shared[2].kind, Kind::Webcam);
        assert_eq!(shared[2].placement, scene[2].placement);
        assert_eq!(
            captures_shown(&shared),
            [key].into_iter().collect(),
            "only the other device opens"
        );
    }

    #[test]
    fn a_text_is_keyed_by_what_it_says_and_how_it_looks_not_its_size() {
        let title = Source::text("GG");
        let key = title.text_key().expect("a text has a key");
        assert!(key.starts_with("\0text:"));
        let mut bigger = title.clone();
        bigger.placement.height = 0.3;
        assert_eq!(bigger.text_key().unwrap(), key, "resized: the same key");
        for change in [
            |s: &mut Source| s.text.words.push('!'),
            |s: &mut Source| s.text.bold = true,
            |s: &mut Source| s.text.outline = true,
            |s: &mut Source| s.text.shadow = false,
            |s: &mut Source| s.color = "#000000".into(),
        ] {
            let mut other = title.clone();
            change(&mut other);
            assert_ne!(other.text_key().unwrap(), key);
        }
        assert_eq!(Source::color("#FFFFFF").text_key(), None);
        assert_eq!((title.color.as_str(), title.text.shadow), ("#FFFFFF", true));
    }

    #[test]
    fn a_color_reads_back_as_its_hue_saturation_and_value() {
        assert_eq!(hex_of_hsv(0.0, 1.0, 1.0), "#FF0000");
        assert_eq!(hex_of_hsv(120.0, 1.0, 1.0), "#00FF00");
        assert_eq!(hex_of_hsv(240.0, 1.0, 0.5), "#000080");
        assert_eq!(hex_of_hsv(-60.0, 1.0, 1.0), "#FF00FF", "a hue wraps");
        assert_eq!(hex_of_hsv(200.0, 0.0, 1.0), "#FFFFFF");
        assert_eq!(hex_of_hsv(200.0, 1.0, 0.0), "#000000");
        for hex in ["#1F6FEB", "#A3E4CD", "#5D4C9A", "#C6FF3D", "#808080"] {
            let (h, s, v) = hsv_of(hex);
            assert_eq!(hex_of_hsv(h, s, v), hex);
        }
        let (h, s, _) = hsv_of("#808080");
        assert_eq!((h, s), (0.0, 0.0), "a grey has no hue");
        let color = Source::color("#1F6FEB");
        assert_eq!((color.kind, color.color.as_str()), (Kind::Color, "#1F6FEB"));
        assert_eq!(color.placement, Placement::default(), "it fills the frame");
        assert_eq!(color.capture_key(), None);
    }

    #[test]
    fn a_capture_is_keyed_by_kind_and_target_and_read_back() {
        let display = Source::display(r"\\.\DISPLAY2");
        let window = Source::window("Discord.EXE");
        assert_eq!(display.capture_key().unwrap(), r"display:\\.\DISPLAY2");
        assert_eq!(window.capture_key().unwrap(), "window:discord.exe");
        assert_eq!(Source::game().capture_key(), None);
        let mut hidden = Source::display("");
        hidden.visible = false;
        let shown = captures_shown(&[display, window, hidden, Source::webcam()]);
        assert_eq!(shown.len(), 2);
        assert_eq!(
            capture_of("window:discord.exe"),
            Some((Kind::Window, "discord.exe"))
        );
        assert_eq!(capture_of("display:"), Some((Kind::Display, "")));
        assert_eq!(capture_of("camera"), None);
    }

    #[test]
    fn anchors_round_trip_through_their_sides() {
        for anchor in Anchor::ALL {
            let (h, v) = anchor.sides();
            assert_eq!(Anchor::from_sides(h, v), anchor);
        }
        assert_eq!(Anchor::BottomRight.sides(), (1, 1));
        assert_eq!(Anchor::Top.sides(), (0, -1));
    }

    #[test]
    fn the_default_scene_is_the_game_alone_and_passes_through() {
        let scene = [Source::game()];
        let out = layers(&scene, QHD, sizes(QHD));
        assert_eq!(out.len(), 1);
        assert_eq!(out[0].dest, PxRect::new(0.0, 0.0, 2560.0, 1440.0));
        assert!(is_passthrough(&out, QHD, QHD));
        // Output scaled down: not a passthrough, but still exactly filling the frame.
        let out = layers(&scene, FHD, sizes(QHD));
        assert_eq!(out[0].dest, PxRect::new(0.0, 0.0, 1920.0, 1080.0));
        assert!(!is_passthrough(&out, FHD, QHD));
    }

    #[test]
    fn a_game_of_another_aspect_is_pillarboxed() {
        let out = layers(&[Source::game()], QHD, sizes((1440, 1080)));
        assert_eq!(out[0].dest, PxRect::new(320.0, 0.0, 1920.0, 1440.0));
        assert!(!is_passthrough(&out, QHD, (1440, 1080)));
    }

    #[test]
    fn the_webcam_keeps_its_corner_and_margin_at_any_size() {
        let scene = [Source::game(), Source::webcam()];
        for frame in [FHD, QHD] {
            let out = layers(&scene, frame, sizes(frame));
            let cam = &out[1];
            let (fw, fh) = (frame.0 as f32, frame.1 as f32);
            let margin = 0.03 * fh;
            assert!((cam.dest.h - 0.25 * fh).abs() < 1e-3);
            assert!((cam.dest.w - cam.dest.h * 16.0 / 9.0).abs() < 1e-3);
            assert!((fw - cam.dest.right() - margin).abs() < 1e-3, "{frame:?}");
            assert!((fh - cam.dest.bottom() - margin).abs() < 1e-3, "{frame:?}");
            assert!((cam.radius - 0.08 * cam.dest.h).abs() < 1e-3);
        }
    }

    #[test]
    fn a_source_without_content_is_left_out_and_hidden_ones_too() {
        let mut hidden = Source::webcam();
        hidden.visible = false;
        let scene = [Source::game(), Source::image("logo.png"), hidden];
        let out = layers(&scene, FHD, sizes(FHD));
        assert_eq!(out.len(), 1);
        assert!(is_passthrough(&out, FHD, FHD));
    }

    #[test]
    fn crop_and_circle_cut_the_texture_and_the_aspect() {
        let mut cam = Source::webcam();
        cam.crop.left = 0.25;
        cam.crop.right = 0.25;
        let (uv, aspect) = crop_of(&cam, CAM);
        assert_eq!((uv.u0, uv.u1, uv.v0, uv.v1), (0.25, 0.75, 0.0, 1.0));
        assert!((aspect - 640.0 / 720.0).abs() < 1e-6);

        cam.crop = Crop::default();
        cam.mask.shape = Shape::Circle;
        let (uv, aspect) = crop_of(&cam, CAM);
        assert!((aspect - 1.0).abs() < 1e-6);
        assert!((uv.u0 - 0.21875).abs() < 1e-6 && (uv.u1 - 0.78125).abs() < 1e-6);
        let out = layers(&[cam], FHD, sizes(FHD));
        assert_eq!(out[0].dest.w, out[0].dest.h);
        assert_eq!(out[0].radius, out[0].dest.w / 2.0);
    }

    #[test]
    fn crops_and_sizes_are_clamped() {
        let mut cam = Source::webcam();
        cam.crop = Crop {
            left: 0.9,
            top: -1.0,
            right: 0.9,
            bottom: 0.0,
        };
        cam.placement.height = 100.0;
        cam.opacity = 7.0;
        cam.border.width = 1.0;
        let out = layers(&[cam], FHD, sizes(FHD));
        let layer = &out[0];
        assert!(layer.uv.u1 > layer.uv.u0);
        assert_eq!(layer.dest.h, HEIGHT_RANGE.1 * 1080.0);
        assert_eq!(layer.opacity, 1.0);
        assert_eq!(layer.border, BORDER_MAX * 1080.0);
    }

    #[test]
    fn a_rect_converts_back_to_its_placement_for_every_anchor() {
        let frame = (1920.0, 1080.0);
        let rect = PxRect::new(1500.0, 760.0, 384.0, 216.0);
        for anchor in Anchor::ALL {
            let placement = Placement::from_rect(rect, frame, anchor);
            let back = placement.rect(frame, 16.0 / 9.0);
            assert!((back.x - rect.x).abs() < 1e-2, "{anchor:?} {back:?}");
            assert!((back.y - rect.y).abs() < 1e-2, "{anchor:?} {back:?}");
            assert!((back.h - rect.h).abs() < 1e-2);
        }
        assert_eq!(Placement::nearest_anchor(rect, frame), Anchor::BottomRight);
        assert_eq!(
            Placement::nearest_anchor(PxRect::new(900.0, 10.0, 100.0, 50.0), frame),
            Anchor::Top
        );
    }

    #[test]
    fn colors_parse_or_fall_back_to_white() {
        assert_eq!(parse_color("#C6FF3D"), [0xC6, 0xFF, 0x3D, 255]);
        assert_eq!(parse_color("#00000080"), [0, 0, 0, 0x80]);
        assert_eq!(parse_color("red"), [255; 4]);
        assert_eq!(parse_color("#12345"), [255; 4]);
    }

    #[test]
    fn a_slideshow_holds_each_picture_then_fades_into_the_next_and_goes_round() {
        let show = Source::slideshow(r"C:\Pictures\Trip");
        let ms = Duration::from_millis;
        let at = |t| show.slide_at(ms(t), 3).unwrap();
        assert_eq!(show.slide_at(ms(0), 0), None);
        let first = at(0);
        assert_eq!((first.shown, first.next, first.fade), (0, 1, 0.0));
        assert_eq!(
            first.due,
            Some(ms(4400)),
            "the fade starts 600 ms before the end"
        );
        let fading = at(4700);
        assert_eq!((fading.shown, fading.next, fading.due), (0, 1, Some(ms(0))));
        assert!((fading.fade - 0.5).abs() < 1e-3);
        assert_eq!((at(5000).shown, at(5000).fade), (1, 0.0));
        assert_eq!((at(10_000).shown, at(10_000).next), (2, 0));
        assert_eq!(at(15_000).shown, 0, "round again");
        // One picture never changes.
        let one = show.slide_at(ms(99_000), 1).unwrap();
        assert_eq!((one.shown, one.fade, one.due), (0, 0.0, None));
        // A quick pace fades over half of it; none quicker than a second.
        let mut quick = show.clone();
        quick.slides.every_ms = 0;
        assert_eq!(quick.slide_at(ms(0), 2).unwrap().due, Some(ms(500)));
        assert_eq!(quick.slide_at(ms(1000), 2).unwrap().shown, 1);
    }

    #[test]
    fn a_shuffled_slideshow_shows_every_picture_each_round_never_one_twice_running() {
        for count in [3, 4, 7, 20] {
            let mut show = Source::slideshow(format!("folder {count}"));
            show.slides.shuffle = true;
            let every = Duration::from_millis(u64::from(show.slides.every_ms));
            let shown: Vec<usize> = (0..count as u32 * 12)
                .map(|i| show.slide_at(every * i, count).unwrap().shown)
                .collect();
            for round in shown.chunks(count) {
                let mut seen = round.to_vec();
                seen.sort_unstable();
                assert_eq!(seen, (0..count).collect::<Vec<_>>(), "all of them, once");
            }
            assert!(shown.windows(2).all(|w| w[0] != w[1]), "{count}: {shown:?}");
            assert!(
                shown
                    .chunks(count)
                    .any(|r| r != (0..count).collect::<Vec<_>>()),
                "shuffled"
            );
            // The next is the one shown next, and the same each time it is asked.
            for i in 0..count as u32 * 12 - 1 {
                let now = show.slide_at(every * i, count).unwrap();
                assert_eq!(now.next, shown[i as usize + 1]);
                assert_eq!(show.slide_at(every * i, count), Some(now));
            }
        }
        // Two pictures take turns.
        let mut two = Source::slideshow("two");
        two.slides.shuffle = true;
        let every = Duration::from_millis(5000);
        let turns: Vec<usize> = (0..6)
            .map(|i| two.slide_at(every * i, 2).unwrap().shown)
            .collect();
        assert_eq!(turns, [0, 1, 0, 1, 0, 1]);
    }

    #[test]
    fn a_slideshow_shows_a_folder_s_pictures_by_name_and_is_keyed_by_its_pace() {
        let names = ["b.JPG", "notes.txt", "A.png", "c.webp", "clip.mp4", "a.gif"];
        assert_eq!(
            slides_of(names.map(String::from).to_vec()),
            ["a.gif", "A.png", "b.JPG", "c.webp"]
        );
        let show = Source::slideshow(r"C:\Trip");
        let mut slower = show.clone();
        slower.slides.every_ms = 10_000;
        assert!(show.slides_key().unwrap().starts_with('\0'));
        assert_eq!(
            show.slides_key(),
            slower.slides_key(),
            "by its folder alone"
        );
        assert_ne!(show.slides_key(), Source::slideshow("other").slides_key());
        assert_eq!(Source::slideshow("").slides_key(), None);
        assert_eq!(Source::game().slides_key(), None);
    }

    #[test]
    fn a_new_pace_goes_on_from_the_picture_shown_its_time_starting_again() {
        use crate::clock::Timestamp;
        let ms = |t: u64| Timestamp::from_nanos(t * 1_000_000);
        let five = Slides::default();
        let ten = Slides {
            every_ms: 10_000,
            ..Slides::default()
        };
        let clock = ShowClock::new(ms(1000));
        assert_eq!(clock.elapsed(ms(13_000), &five), Duration::from_secs(12));
        let slower = clock.repaced(ms(13_000), &five);
        assert_eq!(
            slower,
            ShowClock {
                since: ms(13_000),
                slot: 2
            },
            "the third picture"
        );
        assert_eq!(slower.elapsed(ms(13_000), &ten), Duration::from_secs(20));
        assert_eq!(slower.elapsed(ms(23_000), &ten), Duration::from_secs(30));
        let quick = Slides {
            every_ms: 100,
            ..Slides::default()
        };
        assert_eq!(quick.every(), SLIDE_LEAST);
    }

    // ---- Transform ------------------------------------------------------------

    /// The camera (16:9) in a centered box 0.5 high and `width` wide, held by `align`.
    fn boxed_camera(bounds: Bounds, width: f32, align: Anchor) -> Source {
        let mut cam = Source::webcam();
        cam.mask = Mask::default();
        cam.placement = Placement {
            anchor: Anchor::Center,
            x: 0.0,
            y: 0.0,
            height: 0.5,
            width,
        };
        cam.transform.bounds = bounds;
        cam.transform.align = align;
        cam
    }

    fn only(source: Source) -> Layer {
        let mut found = layers(&[source], FHD, sizes(FHD));
        assert_eq!(found.len(), 1);
        found.remove(0)
    }

    fn near(a: f32, b: f32) -> bool {
        (a - b).abs() < 1e-3
    }

    #[test]
    fn a_picture_fills_its_box_as_its_bounds_say() {
        // A square box 540 px a side, centered: (690, 270).
        let square = PxRect::new(690.0, 270.0, 540.0, 540.0);
        let a = 16.0 / 9.0;
        let (fit, share) = fit_in(square, a, Bounds::Fit, Anchor::Center);
        assert_eq!((fit.w, fit.h), (540.0, 540.0 / a));
        assert!(near(fit.y, 270.0 + (540.0 - 540.0 / a) / 2.0));
        assert_eq!(share, [0.0, 0.0, 1.0, 1.0], "all of it shows");
        let (top, _) = fit_in(square, a, Bounds::Fit, Anchor::Top);
        assert_eq!(top.y, 270.0, "held at the top of its box");
        // Fill covers the box and cuts the sides: centered, an even share each side.
        let (fill, share) = fit_in(square, a, Bounds::Fill, Anchor::Center);
        assert_eq!(fill, square);
        let cut = (1.0 - 1.0 / a) / 2.0;
        assert!(
            near(share[0], cut) && near(share[2], 1.0 - cut),
            "{share:?}"
        );
        // Held left, it keeps its left side.
        let (_, share) = fit_in(square, a, Bounds::Fill, Anchor::Left);
        assert!(near(share[0], 0.0) && near(share[2], 1.0 / a), "{share:?}");
        let (stretch, share) = fit_in(square, a, Bounds::Stretch, Anchor::Center);
        assert_eq!((stretch, share), (square, [0.0, 0.0, 1.0, 1.0]));
        let (wide, _) = fit_in(square, a, Bounds::Width, Anchor::Bottom);
        assert_eq!((wide.w, wide.bottom()), (540.0, 810.0));
        let (tall, share) = fit_in(square, a, Bounds::Height, Anchor::Right);
        assert_eq!((tall.w, tall.h), (540.0, 540.0), "cut to the box");
        assert!(near(share[0], 1.0 - 1.0 / a) && near(share[2], 1.0));
    }

    #[test]
    fn without_a_box_a_source_is_its_picture_s_shape_whatever_its_width_says() {
        let plain = only(boxed_camera(Bounds::None, 3.0, Anchor::Center));
        assert_eq!((plain.dest.w, plain.dest.h), (960.0, 540.0));
        assert_eq!(plain.uv, Uv::FULL);
        // In a box as wide as tall, fitted: letterboxed inside it.
        let fit = only(boxed_camera(Bounds::Fit, 0.5, Anchor::Center));
        assert_eq!((fit.dest.w, fit.dest.h), (540.0, 303.75));
        assert_eq!(
            fit.pivot(),
            (960.0, 540.0),
            "it turns about its box's center"
        );
    }

    #[test]
    fn a_mirrored_picture_swaps_its_texture_and_keeps_the_part_its_alignment_keeps() {
        let mut cam = boxed_camera(Bounds::None, 0.0, Anchor::Center);
        cam.transform.flip_x = true;
        let layer = only(cam.clone());
        assert_eq!((layer.uv.u0, layer.uv.u1), (1.0, 0.0));
        assert_eq!((layer.uv.v0, layer.uv.v1), (0.0, 1.0));
        cam.transform.flip_y = true;
        assert_eq!(only(cam).uv.v0, 1.0);
        // Filling a square box held left, mirrored: the left of the box shows the
        // mirrored picture's left, which is the picture's right.
        let mut filled = boxed_camera(Bounds::Fill, 0.5, Anchor::Left);
        filled.transform.flip_x = true;
        let layer = only(filled);
        assert!(
            near(layer.uv.u0, 1.0) && near(layer.uv.u1, 1.0 - 9.0 / 16.0),
            "{:?}",
            layer.uv
        );
    }

    #[test]
    fn a_turned_layer_is_hit_and_cornered_where_it_is_drawn() {
        let mut cam = boxed_camera(Bounds::None, 0.0, Anchor::Center);
        cam.transform.rotation = 90.0;
        let layer = only(cam);
        assert_eq!(layer.rotation, 90.0);
        // 960 x 540 about (960, 540), a quarter turn: 540 wide, 960 tall.
        assert!(layer.contains((960.0, 100.0)), "above its unturned top");
        assert!(!layer.contains((500.0, 540.0)), "past its turned side");
        let [tl, ..] = layer.corners();
        assert!(near(tl.0, 1230.0) && near(tl.1, 60.0), "{tl:?}");
        let back = layer.unturned(layer.turned((700.0, 400.0)));
        assert!(near(back.0, 700.0) && near(back.1, 400.0));
        // A picture fitted to a tall box is grabbed by the box, where the picture
        // leaves it empty too: a 540 px square box, the picture 540 x 304 in its
        // middle.
        let fit = only(boxed_camera(Bounds::Fit, 0.5, Anchor::Center));
        assert!(near(fit.dest.h, 303.75) && near(fit.boxed.h, 540.0));
        assert!(
            fit.contains((960.0, 300.0)),
            "above the picture, in the box"
        );
        assert!(!fit.contains((960.0, 260.0)), "above the box");
        // Turns are kept within a half turn either way.
        assert_eq!(wrap_degrees(190.0), -170.0);
        assert_eq!(wrap_degrees(-180.0), 180.0);
        assert_eq!(wrap_degrees(f32::NAN), 0.0);
    }

    #[test]
    fn a_turned_or_mirrored_game_is_composited() {
        let game = Source::game();
        assert!(is_passthrough(
            &layers(std::slice::from_ref(&game), FHD, sizes(FHD)),
            FHD,
            FHD
        ));
        let mut turned = game.clone();
        turned.transform.rotation = 180.0;
        assert!(!is_passthrough(
            &layers(&[turned], FHD, sizes(FHD)),
            FHD,
            FHD
        ));
        let mut mirrored = game;
        mirrored.transform.flip_x = true;
        assert!(!is_passthrough(
            &layers(&[mirrored], FHD, sizes(FHD)),
            FHD,
            FHD
        ));
    }

    #[test]
    fn a_dragged_source_keeps_its_box_width() {
        let rect = PxRect::new(100.0, 100.0, 540.0, 270.0);
        let p = Placement::from_rect(rect, (1920.0, 1080.0), Anchor::TopLeft);
        assert!(near(p.width, 0.5) && near(p.height, 0.25));
        assert_eq!(p.boxed((1920.0, 1080.0), 1.0, Bounds::Stretch), rect);
        assert_eq!(p.boxed((1920.0, 1080.0), 1.0, Bounds::None).w, 270.0);
    }
}
