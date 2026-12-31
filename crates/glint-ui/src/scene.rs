//! A renderer-agnostic display list. Named motions produce a [`Scene`] for any
//! instant; the GPU renderer draws it with real glass, and the motion-sheet renderer
//! draws it on the CPU for deterministic goldens. Coordinates are logical pixels,
//! origin top-left.

use serde::Serialize;

use crate::motion::GlintSample;

/// An axis-aligned rectangle.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize)]
pub struct Rect {
    /// Left edge.
    pub x: f64,
    /// Top edge.
    pub y: f64,
    /// Width.
    pub w: f64,
    /// Height.
    pub h: f64,
}

impl Rect {
    /// A rectangle from its edges and size.
    pub const fn new(x: f64, y: f64, w: f64, h: f64) -> Self {
        Self { x, y, w, h }
    }

    /// Center point.
    pub fn center(&self) -> (f64, f64) {
        (self.x + self.w / 2.0, self.y + self.h / 2.0)
    }

    /// A rectangle of size `w` by `h` centered on `(cx, cy)`.
    pub fn centered(cx: f64, cy: f64, w: f64, h: f64) -> Self {
        Self::new(cx - w / 2.0, cy - h / 2.0, w, h)
    }

    /// Grown `k` times about `origin` (below 1 it shrinks toward it).
    pub fn scaled_about(&self, origin: (f64, f64), k: f64) -> Rect {
        Rect::new(
            origin.0 + (self.x - origin.0) * k,
            origin.1 + (self.y - origin.1) * k,
            self.w * k,
            self.h * k,
        )
    }

    /// Whether `other` lies within this, grown by `slack` px on every side.
    pub fn holds(&self, other: &Rect, slack: f64) -> bool {
        other.x >= self.x - slack
            && other.y >= self.y - slack
            && other.x + other.w <= self.x + self.w + slack
            && other.y + other.h <= self.y + self.h + slack
    }

    /// Whether this and `other` share any area (touching edges do not).
    pub fn meets(&self, other: &Rect) -> bool {
        self.x < other.x + other.w
            && other.x < self.x + self.w
            && self.y < other.y + other.h
            && other.y < self.y + self.h
    }

    /// Linear blend toward `other`.
    pub fn lerp(&self, other: &Rect, t: f64) -> Rect {
        let mix = |a: f64, b: f64| a + (b - a) * t;
        Rect::new(
            mix(self.x, other.x),
            mix(self.y, other.y),
            mix(self.w, other.w),
            mix(self.h, other.h),
        )
    }
}

/// The whole of a picture, as an image's texture coordinates.
pub const WHOLE: [f64; 4] = [0.0, 0.0, 1.0, 1.0];

fn is_whole(uv: &[f64; 4]) -> bool {
    *uv == WHOLE
}

/// A turn about a point: an item is drawn, then turned.
#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
pub struct Turn {
    /// Degrees, clockwise.
    pub degrees: f64,
    /// The point it turns about, px.
    pub pivot: (f64, f64),
}

impl Turn {
    /// `p` turned about the pivot.
    pub fn apply(&self, p: (f64, f64)) -> (f64, f64) {
        let (s, c) = self.degrees.to_radians().sin_cos();
        let (dx, dy) = (p.0 - self.pivot.0, p.1 - self.pivot.1);
        (
            self.pivot.0 + dx * c - dy * s,
            self.pivot.1 + dx * s + dy * c,
        )
    }

    /// Moved by `(dx, dy)`, as its item is.
    pub fn moved(self, dx: f64, dy: f64) -> Self {
        Self {
            pivot: (self.pivot.0 + dx, self.pivot.1 + dy),
            ..self
        }
    }
}

/// A rounded rectangle a picture is also cut to: the frame it sits in (Studio's
/// canvas), so a source that reaches its corners rounds with it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize)]
pub struct Clip {
    /// Bounds.
    pub rect: Rect,
    /// Corner radius, px.
    pub radius: f64,
}

/// A soft top edge: what scrolls up under a bar fades out toward it
/// instead of being cut. Stage px, down the stage.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize)]
pub struct Edge {
    /// Where what passes is gone.
    pub top: f64,
    /// Where it is whole again; below `top`.
    pub bottom: f64,
    /// How much of the edge shows, 0 (none) to 1, so it can come in as the
    /// content starts to pass under it.
    pub strength: f64,
}

impl Edge {
    /// How visible a point `y` px down the stage is, 0 to 1. `glass.wgsl`'s
    /// `edge` is the same curve.
    pub fn alpha(&self, y: f64) -> f64 {
        if self.strength <= 0.0 || self.bottom <= self.top {
            return 1.0;
        }
        let t = ((y - self.top) / (self.bottom - self.top)).clamp(0.0, 1.0);
        let eased = t * t * (3.0 - 2.0 * t);
        1.0 - self.strength.clamp(0.0, 1.0) * (1.0 - eased)
    }
}

/// An [`Edge`] over a run of a scene's items, `items[from..to]`: a scrolled list.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize)]
pub struct Fade {
    /// The run's first item.
    pub from: usize,
    /// Just past its last.
    pub to: usize,
    /// The edge they fade toward.
    pub edge: Edge,
}

/// Glass surface kinds, mapped to `glass.surface.*` tokens.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Surface {
    /// Window chrome, the Island, timelines.
    Chrome,
    /// Cards and panels.
    Card,
    /// What floats over content: a source's lens, pills, tips, toasts.
    Popover,
    /// What a control opens over everything: menus, Studio's popover, search.
    Menu,
}

impl Surface {
    /// Its material, as both renderers draw it.
    pub fn look(self, tokens: &glint_core::tokens::Tokens) -> glint_core::tokens::GlassSurface {
        let s = &tokens.glass.surface;
        match self {
            Self::Chrome => s.chrome,
            Self::Card => s.card,
            Self::Popover => s.popover,
            Self::Menu => s.menu,
        }
    }
}

/// One drawable element.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Item {
    /// A glass lens: a frosted panel with soft corners.
    Glass {
        /// Stable name, used in motion-sheet numbers.
        id: &'static str,
        /// Bounds before `scale`.
        rect: Rect,
        /// Corner radius, px; half the shorter side makes a pill.
        radius: f64,
        /// Which surface tokens apply.
        surface: Surface,
        /// 0 to 1.
        opacity: f64,
        /// About the center.
        scale: f64,
        /// 1 is normal; below dims (a failed save).
        brightness: f64,
        /// A glint pass crossing it.
        glint: Option<GlintSample>,
    },
    /// The buffer ring.
    Ring {
        /// Stable name.
        id: &'static str,
        /// Center x.
        cx: f64,
        /// Center y.
        cy: f64,
        /// Radius to the stroke center, px.
        radius: f64,
        /// Stroke width, px.
        width: f64,
        /// 0 to 1.
        opacity: f64,
        /// About the center.
        scale: f64,
        /// Glint position around the ring in turns from 12 o'clock, clockwise.
        glint_turn: f64,
        /// Glint strength; 0 when none.
        glint_intensity: f64,
        /// The glint's tail, turns from its head: positive lies clockwise of it (the
        /// glint runs anticlockwise), negative the other way.
        glint_tail: f64,
    },
    /// The Island's rim: two lights along a lens's edge, warm and cool,
    /// and a comet; its line, glow, tail and colors come from the `island` tokens.
    Rim {
        /// Stable name.
        id: &'static str,
        /// The lens it lights.
        rect: Rect,
        /// The lens's corner radius, px.
        radius: f64,
        /// Where the warm light is centered, turns round from the top center,
        /// clockwise; the cool one is opposite.
        turn: f64,
        /// The rim's light, 0 to 1.
        strength: f64,
        /// The comet's head, turns round.
        comet: f64,
        /// The comet's light; 0 when none runs.
        comet_intensity: f64,
        /// 0 to 1.
        opacity: f64,
    },
    /// A ring segment (the saved length).
    Arc {
        /// Stable name.
        id: &'static str,
        /// Center x.
        cx: f64,
        /// Center y.
        cy: f64,
        /// Radius, px.
        radius: f64,
        /// Stroke width, px.
        width: f64,
        /// Start, turns from 12 o'clock, clockwise.
        start_turn: f64,
        /// Length, turns.
        sweep_turn: f64,
        /// 0 to 1.
        opacity: f64,
    },
    /// A flat shape: a control's fill, a selection, a focus ring (`stroke` > 0 draws
    /// only an outline that wide).
    Fill {
        /// Stable name.
        id: &'static str,
        /// Bounds.
        rect: Rect,
        /// Corner radius, px; half the shorter side makes a pill.
        radius: f64,
        /// Color.
        ink: Ink,
        /// 0 to 1, times the ink's own strength.
        opacity: f64,
        /// Outline width, px; 0 fills.
        stroke: f64,
        /// Turned as a Studio source is (a turned source's selection).
        #[serde(skip_serializing_if = "Option::is_none")]
        turn: Option<Turn>,
    },
    /// A straight line (Studio's snap guides).
    Line {
        /// Stable name.
        id: &'static str,
        /// Start x.
        x0: f64,
        /// Start y.
        y0: f64,
        /// End x.
        x1: f64,
        /// End y.
        y1: f64,
        /// Width, px.
        width: f64,
        /// Color.
        ink: Ink,
        /// 0 to 1.
        opacity: f64,
    },
    /// A picture (a game frame, the camera, an image source).
    Image {
        /// Stable name.
        id: &'static str,
        /// Where it lands.
        rect: Rect,
        /// Corner cut, px (top-left and bottom-right): a chamfered mask the user
        /// chose for a source. The interface itself never cuts corners.
        chamfer: f64,
        /// Corner rounding, px, on all four corners; half the shorter side makes a
        /// circle or a pill. Used when `chamfer` is 0.
        radius: f64,
        /// The pixels.
        picture: Picture,
        /// 0 to 1.
        opacity: f64,
        /// Blur radius, px, for a blur-up. Drawn by the CPU raster (the overlay's);
        /// the GPU renderer draws the picture sharp.
        blur: f64,
        /// The frame it is also cut to, if any.
        #[serde(skip_serializing_if = "Option::is_none")]
        clip: Option<Clip>,
        /// The part of the picture shown: left, top, right and bottom, 0 to 1; a
        /// mirror runs from 1 to 0. The whole picture is [`WHOLE`].
        #[serde(skip_serializing_if = "is_whole")]
        uv: [f64; 4],
        /// Turned about a point, as a Studio source is.
        #[serde(skip_serializing_if = "Option::is_none")]
        turn: Option<Turn>,
        /// It lies on another picture (a slideshow's leaving slide on the next), not
        /// on the page: faded, it mixes with it as light, in both renderers and
        /// whatever the theme. Otherwise, faded, it blends as the
        /// snapshots blend it over the page's ground.
        #[serde(skip_serializing_if = "std::ops::Not::not")]
        on_picture: bool,
    },
    /// A soft shadow under a rounded rectangle: the glass's (`glass.shadow`, the
    /// theme's shadow color and strength), cast by something that is not glass
    /// (Studio's canvas).
    Shadow {
        /// Stable name.
        id: &'static str,
        /// The shape casting it.
        rect: Rect,
        /// Its corner radius, px.
        radius: f64,
        /// 0 to 1, times the theme's shadow strength.
        opacity: f64,
    },
    /// A picture's light round it, as a screen lights a dark wall: its
    /// corners' colors mixed across it, spilling past its edge and falling off over
    /// `reach`, at the theme's `bloom` strength. Drawn under the picture.
    Bloom {
        /// Stable name.
        id: &'static str,
        /// The picture it comes from.
        rect: Rect,
        /// Its corner radius, px.
        radius: f64,
        /// How far past its edge its light goes, px: a screen's
        /// `glass.bloom.reach`, Studio's canvas its own.
        reach: f64,
        /// Its corners' colors, sRGB 0 to 1: top left, top right, bottom left,
        /// bottom right.
        colors: [[f64; 3]; 4],
        /// 0 to 1, times the theme's strength.
        opacity: f64,
    },
    /// A line of text; `(x, y)` is the top-left of its line box.
    #[cfg(feature = "text")]
    Text {
        /// Stable name.
        id: &'static str,
        /// Left.
        x: f64,
        /// Top of the line box.
        y: f64,
        /// The shaped run.
        run: crate::text::TextRun,
        /// Color.
        ink: Ink,
        /// 0 to 1.
        opacity: f64,
    },
    /// A clip thumbnail (procedural).
    Thumb {
        /// Stable name.
        id: &'static str,
        /// Bounds before `scale`.
        rect: Rect,
        /// Corner radius, px.
        radius: f64,
        /// Blur radius, px (blur-up).
        blur: f64,
        /// 0 to 1.
        opacity: f64,
        /// About the center.
        scale: f64,
    },
    /// Frost: the blurred backdrop under it, read as a lens reads it but
    /// clear: no tint, rim or light. Studio's canvas while Glint is in the background.
    /// Without a backdrop (the overlay) it draws nothing.
    Frost {
        /// Stable name.
        id: &'static str,
        /// Bounds.
        rect: Rect,
        /// Corner radius, px.
        radius: f64,
        /// 0 (sharp: none of it) to 1 (wholly blurred).
        opacity: f64,
    },
    /// Light over whatever is behind the window: the overlay's lenses, arcs
    /// and points of light, which have no backdrop to read. Drawn by the CPU raster
    /// (the overlay's); the GPU renderer draws a lens as glass and a beam as an arc.
    Light {
        /// Stable name.
        id: &'static str,
        /// Its shape and light.
        light: Light,
        /// 0 to 1.
        opacity: f64,
    },
    /// A part of the intro: the ground, the mark, a line of
    /// light, the greeting, the Island's outline, a soft light.
    Intro {
        /// Stable name.
        id: &'static str,
        /// Which part, and how it is lit.
        part: IntroPart,
        /// 0 to 1.
        opacity: f64,
    },
}

/// A part of the intro, lit as [`crate::welcome`] lights it.
/// Always the night's colors: it is the splash, whatever the theme.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub enum IntroPart {
    /// The night and its drifting lights, over the app.
    Ground(crate::welcome::GroundLook),
    /// The mark: the ring as far as written, the glint once struck.
    Mark(crate::welcome::MarkLook),
    /// A line along a path: the streak that writes the ring, or the greeting's last
    /// stroke carried on to the Island. Its path is its field's.
    Line {
        /// Where the field lies.
        rect: Rect,
        /// The path as data ([`crate::welcome::Fields`]).
        field: Field,
        /// How it is drawn now.
        look: crate::welcome::LineLook,
    },
    /// The greeting as far as written: its field's letters.
    Greeting {
        /// Where the field lies.
        rect: Rect,
        /// The letters as data.
        field: Field,
        /// How it is lit now.
        look: crate::welcome::GreetingLook,
    },
    /// The Island's outline, drawn round from its left end.
    Outline(crate::welcome::OutlineLook),
    /// A soft light laid on.
    Light(crate::welcome::LightLook),
    /// Northern lights over water: what the welcome plays on.
    Aurora(crate::aurora::Aurora),
}

impl IntroPart {
    /// The box it draws in.
    pub fn bounds(&self) -> Rect {
        match self {
            IntroPart::Ground(g) => g.window,
            IntroPart::Aurora(a) => a.window,
            IntroPart::Mark(m) => {
                let k = &m.mark;
                // The mark lies within its side about its middle; grown and blurred
                // as it goes.
                let half = k.side * m.grow * 0.6 + 3.0 * m.blur + 2.0;
                Rect::new(k.middle.0 - half, k.middle.1 - half, 2.0 * half, 2.0 * half)
            }
            IntroPart::Line { rect, .. } | IntroPart::Greeting { rect, .. } => *rect,
            IntroPart::Outline(o) => {
                let r = o.island;
                let pad = o.width + 1.0;
                Rect::new(r.x - pad, r.y - pad, r.w + 2.0 * pad, r.h + 2.0 * pad)
            }
            IntroPart::Light(l) => Rect::new(
                l.at.0 - l.radius,
                l.at.1 - l.radius,
                2.0 * l.radius,
                2.0 * l.radius,
            ),
        }
    }

    /// Moved by `f`, lengths times `k`.
    fn mapped(&mut self, f: &impl Fn((f64, f64)) -> (f64, f64), k: f64) {
        use crate::welcome::Mapped;
        let moved = |r: &Rect| {
            let (x, y) = f((r.x, r.y));
            Rect::new(x, y, r.w * k, r.h * k)
        };
        match self {
            IntroPart::Ground(g) => *g = g.mapped(f, k),
            IntroPart::Mark(m) => *m = m.mapped(f, k),
            IntroPart::Line { rect, look, .. } => {
                *rect = moved(rect);
                *look = look.mapped(f, k);
            }
            IntroPart::Greeting { rect, look, .. } => {
                *rect = moved(rect);
                *look = look.mapped(f, k);
            }
            IntroPart::Outline(o) => *o = o.mapped(f, k),
            IntroPart::Light(l) => *l = l.mapped(f, k),
            IntroPart::Aurora(a) => *a = a.mapped(f, k),
        }
    }

    fn shift(&mut self, dx: f64, dy: f64) {
        self.mapped(&|p: (f64, f64)| (p.0 + dx, p.1 + dy), 1.0);
    }

    fn scale_about(&mut self, origin: (f64, f64), k: f64) {
        self.mapped(
            &|p: (f64, f64)| {
                (
                    origin.0 + (p.0 - origin.0) * k,
                    origin.1 + (p.1 - origin.1) * k,
                )
            },
            k,
        );
    }
}

/// The shape a [`Item::Light`] takes; its strengths come from the `overlay` tokens.
#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
pub enum Light {
    /// A lens lit at its edges: a clear navy body over a deep soft shadow,
    /// the cool light inside its top, a hairline of light brightest at the top and a
    /// specular top line; a halo round it while it is lit. Its body and its edges are
    /// drawn apart, so a picture can sit between them.
    Lens {
        /// Bounds before `scale`.
        rect: Rect,
        /// Corner radius, px; half the shorter side makes a pill.
        radius: f64,
        /// About the center.
        scale: f64,
        /// Its shadow, body and inner light, 0 to 1.
        body: f64,
        /// Its hairline and specular top line, 0 to 1.
        edge: f64,
        /// Its halo, 0 to 1.
        glow: f64,
        /// Light filling it, 0 to 1: what a picture resolves out of.
        fill: f64,
        /// 1 is normal; below dims (a failed save), above lifts (under the pointer).
        brightness: f64,
        /// The color of its light.
        tone: Tone,
        /// A glint pass crossing it.
        glint: Option<GlintSample>,
    },
    /// A quiet panel: the night's navy, flat, and an even hairline of
    /// white all round; no shadow, halo or gloss. Its edge turns to its tone while it
    /// says something (a save being caught, a failure). Its body and its edge are
    /// drawn apart, so a picture can sit between them.
    Plate {
        /// Bounds before `scale`.
        rect: Rect,
        /// Corner radius, px; half the shorter side makes a pill.
        radius: f64,
        /// About the center.
        scale: f64,
        /// Its body, 0 to 1.
        body: f64,
        /// Its white hairline, 0 to 1.
        edge: f64,
        /// Its edge in its tone, 0 to 1, over the hairline.
        toned: f64,
        /// 1 is normal; above, its edge and body lift (under the interact keys).
        brightness: f64,
        /// The color of its toned edge.
        tone: Tone,
        /// A glint running along its top edge.
        glint: Option<GlintSample>,
    },
    /// A thin streak of light along a curve: mint at its head, icy blue
    /// along it, a lavender undertone at its tail, tapering to nothing there, over a
    /// faint line of the night's navy so it reads on snow.
    Streak {
        /// The curve: a cubic Bézier's ends and controls, in order.
        path: [(f64, f64); 4],
        /// The lit stretch along it, 0 to 1: its tail, then its head.
        span: (f64, f64),
        /// Its head's width, px.
        width: f64,
        /// The navy under it, 0 to 1.
        under: f64,
    },
    /// Glint's four-pointed star, small: its light in a tone, a soft
    /// bloom round it, and the night's navy under it so it reads on snow.
    Star {
        /// Its centre x.
        cx: f64,
        /// Its centre y.
        cy: f64,
        /// Its half width and half height, px.
        arms: (f64, f64),
        /// Its soft light, 0 to 1.
        bloom: f64,
        /// The navy under it, 0 to 1.
        under: f64,
        /// Its light.
        tone: Tone,
    },
    /// The night's navy rising under a picture's foot, so words on it read:
    /// clear `reach` px above the foot, the `overlay.scrim` strength at it.
    Scrim {
        /// The picture's bounds; the scrim keeps to its rounded foot.
        rect: Rect,
        /// Its corner radius, px.
        radius: f64,
        /// How far above the foot it starts, px.
        reach: f64,
    },
    /// A ring, an arc or a dot in a tone, flat: an arc `width` wide round
    /// `radius`; a radius of 0 makes a dot `width` across.
    Mark {
        /// Center x.
        cx: f64,
        /// Center y.
        cy: f64,
        /// Radius to the stroke's middle, px; 0 for a dot.
        radius: f64,
        /// The stroke's width, or the dot's, px.
        width: f64,
        /// Start, turns from 12 o'clock, clockwise.
        start_turn: f64,
        /// Length, turns.
        sweep_turn: f64,
        /// Its color.
        tone: Tone,
    },
    /// A point of light: a small bright core in a soft glow (the HUD's live light).
    Spark {
        /// Center x.
        cx: f64,
        /// Center y.
        cy: f64,
        /// The core's radius, px.
        radius: f64,
        /// The color of its light.
        tone: Tone,
    },
}

impl Light {
    /// Moves it `dx` across and `dy` down.
    pub fn shift(&mut self, dx: f64, dy: f64) {
        match self {
            Light::Lens { rect, .. } | Light::Plate { rect, .. } | Light::Scrim { rect, .. } => {
                rect.x += dx;
                rect.y += dy;
            }
            Light::Spark { cx, cy, .. }
            | Light::Mark { cx, cy, .. }
            | Light::Star { cx, cy, .. } => {
                *cx += dx;
                *cy += dy;
            }
            Light::Streak { path, .. } => {
                for p in path {
                    p.0 += dx;
                    p.1 += dy;
                }
            }
        }
    }

    /// What it covers, px, its soft light left out.
    pub fn bounds(&self) -> Rect {
        match *self {
            Light::Lens { rect, scale: k, .. } | Light::Plate { rect, scale: k, .. } => {
                let (cx, cy) = rect.center();
                Rect::centered(cx, cy, rect.w * k, rect.h * k)
            }
            Light::Scrim { rect, .. } => rect,
            Light::Mark {
                cx,
                cy,
                radius,
                width,
                ..
            } => {
                let r = radius + width / 2.0;
                Rect::centered(cx, cy, 2.0 * r, 2.0 * r)
            }
            Light::Spark { cx, cy, radius, .. } => {
                Rect::centered(cx, cy, 2.0 * radius, 2.0 * radius)
            }
            Light::Star { cx, cy, arms, .. } => Rect::centered(cx, cy, 2.0 * arms.0, 2.0 * arms.1),
            Light::Streak { path, width, .. } => {
                let xs = path.map(|p| p.0);
                let ys = path.map(|p| p.1);
                let (x0, x1) = (
                    xs.iter().copied().fold(f64::INFINITY, f64::min),
                    xs.iter().copied().fold(f64::NEG_INFINITY, f64::max),
                );
                let (y0, y1) = (
                    ys.iter().copied().fold(f64::INFINITY, f64::min),
                    ys.iter().copied().fold(f64::NEG_INFINITY, f64::max),
                );
                Rect::new(
                    x0 - width,
                    y0 - width,
                    x1 - x0 + 2.0 * width,
                    y1 - y0 + 2.0 * width,
                )
            }
        }
    }
}

/// The color of the overlay's light.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub enum Tone {
    /// The accent: all is well.
    Accent,
    /// The warm light (the Island's gold): something needs a look.
    Warm,
    /// White: no message (a ring's track).
    Plain,
}

/// Matches every kind of item on `$field`, a field they all have, and gives `$then`
/// for each (text's only where text is built).
macro_rules! every_kind {
    ($item:expr, $field:ident => $then:expr) => {
        match $item {
            Item::Glass { $field, .. }
            | Item::Ring { $field, .. }
            | Item::Rim { $field, .. }
            | Item::Arc { $field, .. }
            | Item::Fill { $field, .. }
            | Item::Line { $field, .. }
            | Item::Image { $field, .. }
            | Item::Shadow { $field, .. }
            | Item::Bloom { $field, .. }
            | Item::Thumb { $field, .. }
            | Item::Frost { $field, .. }
            | Item::Light { $field, .. }
            | Item::Intro { $field, .. } => $then,
            #[cfg(feature = "text")]
            Item::Text { $field, .. } => $then,
        }
    };
}

impl Item {
    /// Makes it `k` times as visible.
    pub fn fade(&mut self, k: f64) {
        every_kind!(self, opacity => *opacity *= k);
    }

    /// Moves it `dx` across and `dy` down, with what cuts or turns it.
    pub fn shift(&mut self, dx: f64, dy: f64) {
        let moved = |r: &mut Rect| {
            r.x += dx;
            r.y += dy;
        };
        let turned = |t: &mut Option<Turn>| *t = t.map(|t| t.moved(dx, dy));
        match self {
            Item::Glass { rect, .. }
            | Item::Rim { rect, .. }
            | Item::Shadow { rect, .. }
            | Item::Bloom { rect, .. }
            | Item::Thumb { rect, .. }
            | Item::Frost { rect, .. } => moved(rect),
            Item::Fill { rect, turn, .. } => {
                moved(rect);
                turned(turn);
            }
            Item::Image {
                rect, clip, turn, ..
            } => {
                moved(rect);
                if let Some(c) = clip {
                    moved(&mut c.rect);
                }
                turned(turn);
            }
            Item::Ring { cx, cy, .. } | Item::Arc { cx, cy, .. } => {
                *cx += dx;
                *cy += dy;
            }
            Item::Line { x0, y0, x1, y1, .. } => {
                *x0 += dx;
                *x1 += dx;
                *y0 += dy;
                *y1 += dy;
            }
            #[cfg(feature = "text")]
            Item::Text { x, y, .. } => {
                *x += dx;
                *y += dy;
            }
            Item::Light { light, .. } => light.shift(dx, dy),
            Item::Intro { part, .. } => part.shift(dx, dy),
        }
    }

    /// Its stable name.
    pub fn id(&self) -> &'static str {
        every_kind!(self, id => id)
    }

    /// The box it is drawn in, before its own `scale` and any turn: a shadow's and a
    /// light's by their shape, not how far they spread.
    pub fn bounds(&self) -> Rect {
        match self {
            Item::Glass { rect, .. }
            | Item::Rim { rect, .. }
            | Item::Fill { rect, .. }
            | Item::Image { rect, .. }
            | Item::Shadow { rect, .. }
            | Item::Bloom { rect, .. }
            | Item::Thumb { rect, .. }
            | Item::Frost { rect, .. } => *rect,
            Item::Ring {
                cx,
                cy,
                radius,
                width,
                ..
            }
            | Item::Arc {
                cx,
                cy,
                radius,
                width,
                ..
            } => {
                let r = radius + width / 2.0;
                Rect::new(cx - r, cy - r, 2.0 * r, 2.0 * r)
            }
            Item::Line { x0, y0, x1, y1, .. } => {
                Rect::new(x0.min(*x1), y0.min(*y1), (x1 - x0).abs(), (y1 - y0).abs())
            }
            Item::Light { light, .. } => light.bounds(),
            Item::Intro { part, .. } => part.bounds(),
            #[cfg(feature = "text")]
            Item::Text { x, y, run, .. } => {
                Rect::new(*x, *y, f64::from(run.width), f64::from(run.height))
            }
        }
    }

    /// Grown `k` times about `origin`: a control pressed in or lifted toward the
    /// hand, a popover springing from its button. Shapes, strokes and corners grow
    /// with it; a line of text moves with it but keeps its size, since its glyphs are
    /// shaped for one; a picture's cut and a turn's pivot move with it.
    #[expect(clippy::too_many_lines, reason = "one arm per item kind")]
    pub fn scale_about(&mut self, origin: (f64, f64), k: f64) {
        let at = |p: (f64, f64)| {
            (
                origin.0 + (p.0 - origin.0) * k,
                origin.1 + (p.1 - origin.1) * k,
            )
        };
        let turned = |t: &mut Option<Turn>| {
            if let Some(t) = t {
                t.pivot = at(t.pivot);
            }
        };
        match self {
            Item::Glass { rect, radius, .. }
            | Item::Rim { rect, radius, .. }
            | Item::Shadow { rect, radius, .. }
            | Item::Thumb { rect, radius, .. }
            | Item::Frost { rect, radius, .. } => {
                *rect = rect.scaled_about(origin, k);
                *radius *= k;
            }
            Item::Bloom {
                rect,
                radius,
                reach,
                ..
            } => {
                *rect = rect.scaled_about(origin, k);
                *radius *= k;
                *reach *= k;
            }
            Item::Fill {
                rect,
                radius,
                stroke,
                turn,
                ..
            } => {
                *rect = rect.scaled_about(origin, k);
                *radius *= k;
                *stroke *= k;
                turned(turn);
            }
            Item::Image {
                rect,
                chamfer,
                radius,
                clip,
                turn,
                ..
            } => {
                *rect = rect.scaled_about(origin, k);
                *chamfer *= k;
                *radius *= k;
                if let Some(c) = clip {
                    c.rect = c.rect.scaled_about(origin, k);
                    c.radius *= k;
                }
                turned(turn);
            }
            Item::Ring {
                cx,
                cy,
                radius,
                width,
                ..
            }
            | Item::Arc {
                cx,
                cy,
                radius,
                width,
                ..
            } => {
                (*cx, *cy) = at((*cx, *cy));
                *radius *= k;
                *width *= k;
            }
            Item::Line {
                x0,
                y0,
                x1,
                y1,
                width,
                ..
            } => {
                (*x0, *y0) = at((*x0, *y0));
                (*x1, *y1) = at((*x1, *y1));
                *width *= k;
            }
            Item::Light { light, .. } => match light {
                Light::Lens { rect, radius, .. }
                | Light::Plate { rect, radius, .. }
                | Light::Scrim { rect, radius, .. } => {
                    *rect = rect.scaled_about(origin, k);
                    *radius *= k;
                }
                Light::Mark {
                    cx,
                    cy,
                    radius,
                    width,
                    ..
                } => {
                    (*cx, *cy) = at((*cx, *cy));
                    *radius *= k;
                    *width *= k;
                }
                Light::Spark { cx, cy, radius, .. } => {
                    (*cx, *cy) = at((*cx, *cy));
                    *radius *= k;
                }
                Light::Star { cx, cy, arms, .. } => {
                    (*cx, *cy) = at((*cx, *cy));
                    *arms = (arms.0 * k, arms.1 * k);
                }
                Light::Streak { path, width, .. } => {
                    for p in path.iter_mut() {
                        *p = at(*p);
                    }
                    *width *= k;
                }
            },
            Item::Intro { part, .. } => part.scale_about(origin, k),
            #[cfg(feature = "text")]
            Item::Text { x, y, run, .. } => {
                // Its middle follows the scale; its glyphs keep their size.
                let (w, h) = (f64::from(run.width), f64::from(run.height));
                let (cx, cy) = at((*x + w / 2.0, *y + h / 2.0));
                (*x, *y) = (cx - w / 2.0, cy - h / 2.0);
            }
        }
    }

    /// How visible it is, 0 to 1.
    pub fn opacity(&self) -> f64 {
        every_kind!(self, opacity => *opacity)
    }
}

/// Everything visible at one instant, back to front.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Scene {
    /// Stage width, px.
    pub width: f64,
    /// Stage height, px.
    pub height: f64,
    /// Items painted into the backdrop, over the sky: what glass blurs (Studio's
    /// canvas behind its panels). Shadows, blooms, fills, lines, text and pictures
    /// only.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub backdrop: Vec<Item>,
    /// Scenes drawn over the backdrop and under the items, each at a place and a size
    /// of its own. What is in their backdrops lies over this one's.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub insets: Vec<Inset>,
    /// Items, painted in order.
    pub items: Vec<Item>,
    /// Runs of `items` that fade toward a soft edge, in order, apart.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub fades: Vec<Fade>,
    /// The sky: where its lights' drift is, and the intro's fold ([`crate::sky`]).
    pub sky: crate::sky::Sky,
    /// The pointer as a light on the glass, where it is over the stage.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pointer: Option<Pointer>,
}

/// A scene within another: the window the welcome's guide is tried in.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Inset {
    /// What it shows. Its sky, its pointer's light and its own insets are not drawn.
    pub scene: Scene,
    /// Its left edge on the stage, px.
    pub x: f64,
    /// Its top edge, px.
    pub y: f64,
    /// Stage px for each of its own.
    pub scale: f64,
    /// The part of the stage it shows in; the rest of it is cut away.
    pub within: Rect,
}

/// The pointer as a light: where it is on the stage and how strongly it
/// shines (it comes and goes with the pointer).
#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
pub struct Pointer {
    /// Across, px.
    pub x: f64,
    /// Down, px.
    pub y: f64,
    /// 0 to 1.
    pub strength: f64,
}

impl Scene {
    /// A scene of `items` on a `width` by `height` stage, with nothing in the backdrop.
    pub fn new(width: f64, height: f64, items: Vec<Item>) -> Self {
        Self {
            width,
            height,
            backdrop: Vec::new(),
            insets: Vec::new(),
            items,
            fades: Vec::new(),
            sky: crate::sky::Sky::default(),
            pointer: None,
        }
    }
}

/// A color by role, resolved from the tokens and theme by the renderer.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Ink {
    /// Primary text.
    Primary,
    /// Secondary text.
    Secondary,
    /// The accent.
    Accent,
    /// Text on an accent fill.
    OnAccent,
    /// Control fill.
    Fill,
    /// A control's well: a shade sunk into the glass.
    Well,
    /// Hairlines and dividers.
    Line,
    /// The window background.
    Background,
    /// The black behind a clip full screen.
    Theatre,
    /// The close button under the pointer.
    Close,
    /// The glyph on it.
    OnClose,
    /// Lavender light: just outside a lit card's edge.
    Halo,
    /// Icy blue light, not the accent: the keyboard's focus, a card's hover edge.
    Glacier,
}

/// A picture: BGRA rows, `width * 4` bytes each. `key` names its content: equal keys
/// mean equal pixels, so renderers upload it once.
#[derive(Clone, Debug, PartialEq)]
pub struct Picture {
    /// Content identity.
    pub key: u64,
    /// Width in pixels.
    pub width: u32,
    /// Height in pixels.
    pub height: u32,
    /// The pixels.
    pub bgra: std::sync::Arc<[u8]>,
}

impl Picture {
    /// This picture with its colour turned `saturation` of the way back (0 grey, 1 as
    /// it is) and each side `share` of its length, every pixel the average of those
    /// it covers, keyed apart: an older clip, as it recedes.
    pub fn muted(&self, saturation: f64, share: f64) -> Self {
        let k = share.clamp(0.0, 1.0);
        let side = |n: u32| ((f64::from(n) * k).ceil() as u32).max(1);
        let whole = glint_core::media::Bgra {
            width: self.width,
            height: self.height,
            data: std::sync::Arc::clone(&self.bgra),
        };
        let small = whole.resized(side(self.width), side(self.height));
        let s = saturation.clamp(0.0, 1.0);
        // In 16-bit fixed point, as it is worked out for every pixel of six copies
        // the moment a clip is saved.
        let kept = (s * 256.0).round() as i64;
        let bgra: Vec<u8> = small
            .data
            .as_chunks::<4>()
            .0
            .iter()
            .flat_map(|px| {
                let [b, g, r] = [px[0], px[1], px[2]].map(i64::from);
                // Rec. 709 luma (0.0722, 0.7152, 0.2126): grey keeps the light.
                let luma = 4732 * b + 46871 * g + 13933 * r;
                let ch = |v: i64| {
                    let out = luma + ((v << 16) - luma) * kept / 256;
                    ((out + 32768) >> 16).clamp(0, 255) as u8
                };
                [ch(b), ch(g), ch(r), px[3]]
            })
            .collect();
        let level = (s * 1000.0).round() as u64;
        Self {
            key: self.key.rotate_left(17)
                ^ (level << 8)
                ^ (u64::from(small.width) << 40)
                ^ 0x4D55_7465,
            width: small.width,
            height: small.height,
            bgra: bgra.into(),
        }
    }

    /// A PNG's pixels as a picture, keyed by `name` (usually its path) and its bytes,
    /// so a changed file is a new picture. `None` when it does not decode.
    pub fn from_png(bytes: &[u8], name: &str) -> Option<Self> {
        let pixmap = tiny_skia::Pixmap::decode_png(bytes).ok()?;
        let bgra: Vec<u8> = pixmap
            .data()
            .as_chunks::<4>()
            .0
            .iter()
            .flat_map(|p| [p[2], p[1], p[0], p[3]])
            .collect();
        let key = name
            .bytes()
            .fold(0xC0FF_EE00_u64, |h, b| h.rotate_left(5) ^ u64::from(b))
            ^ u64::from(pixmap.width()) << 32
            ^ bytes.len() as u64;
        Some(Self {
            key,
            width: pixmap.width(),
            height: pixmap.height(),
            bgra: std::sync::Arc::from(bgra),
        })
    }
}

/// Numbers laid out as a picture (the intro's letters and paths): RGBA rows,
/// `width * 4` bytes each, read as data and never as color. `key` names its content,
/// so renderers upload it once.
#[derive(Clone, Debug, PartialEq)]
pub struct Field {
    /// Content identity.
    pub key: u64,
    /// Width in pixels.
    pub width: u32,
    /// Height in pixels.
    pub height: u32,
    /// The values.
    pub rgba: std::sync::Arc<[u8]>,
}

impl Field {
    /// The four values of the pixel at `(x, y)`, clamped to the field.
    pub fn texel(&self, x: i64, y: i64) -> [u8; 4] {
        let x = x.clamp(0, i64::from(self.width) - 1) as usize;
        let y = y.clamp(0, i64::from(self.height) - 1) as usize;
        let i = (y * self.width as usize + x) * 4;
        [
            self.rgba[i],
            self.rgba[i + 1],
            self.rgba[i + 2],
            self.rgba[i + 3],
        ]
    }

    /// The four values at `(u, v)` (0 to 1 across and down), mixed from the four
    /// nearest pixels as a GPU's linear sampler mixes them, 0 to 1 each.
    pub fn sample(&self, u: f64, v: f64) -> [f64; 4] {
        let x = u * f64::from(self.width) - 0.5;
        let y = v * f64::from(self.height) - 0.5;
        let (x0, y0) = (x.floor(), y.floor());
        let (fx, fy) = (x - x0, y - y0);
        let (x0, y0) = (x0 as i64, y0 as i64);
        let [a, b, c, d] = [
            self.texel(x0, y0),
            self.texel(x0 + 1, y0),
            self.texel(x0, y0 + 1),
            self.texel(x0 + 1, y0 + 1),
        ];
        std::array::from_fn(|i| {
            let top = f64::from(a[i]) + (f64::from(b[i]) - f64::from(a[i])) * fx;
            let bottom = f64::from(c[i]) + (f64::from(d[i]) - f64::from(c[i])) * fx;
            (top + (bottom - top) * fy) / 255.0
        })
    }
}

impl Serialize for Field {
    fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        use serde::ser::SerializeStruct;
        let mut st = s.serialize_struct("Field", 3)?;
        st.serialize_field("key", &self.key)?;
        st.serialize_field("width", &self.width)?;
        st.serialize_field("height", &self.height)?;
        st.end()
    }
}

impl Serialize for Picture {
    fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        use serde::ser::SerializeStruct;
        let mut st = s.serialize_struct("Picture", 3)?;
        st.serialize_field("key", &self.key)?;
        st.serialize_field("width", &self.width)?;
        st.serialize_field("height", &self.height)?;
        st.end()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fill(rect: Rect) -> Item {
        Item::Fill {
            id: "f",
            rect,
            radius: 4.0,
            ink: Ink::Fill,
            opacity: 1.0,
            stroke: 1.0,
            turn: None,
        }
    }

    #[test]
    fn an_item_scales_about_a_point_with_its_corners_and_stroke() {
        let mut f = fill(Rect::new(10.0, 10.0, 20.0, 10.0));
        f.scale_about((20.0, 15.0), 0.5);
        assert_eq!(f.bounds(), Rect::new(15.0, 12.5, 10.0, 5.0));
        let Item::Fill { radius, stroke, .. } = f else {
            unreachable!()
        };
        assert_eq!((radius, stroke), (2.0, 0.5));
        // A ring keeps its middle when scaled about it, and grows with its stroke.
        let mut ring = Item::Arc {
            id: "a",
            cx: 50.0,
            cy: 50.0,
            radius: 10.0,
            width: 2.0,
            start_turn: 0.0,
            sweep_turn: 1.0,
            opacity: 1.0,
        };
        ring.scale_about((50.0, 50.0), 2.0);
        assert_eq!(ring.bounds(), Rect::new(28.0, 28.0, 44.0, 44.0));
        // Scaling by 1 changes nothing.
        let before = fill(Rect::new(3.0, 4.0, 5.0, 6.0));
        let mut after = before.clone();
        after.scale_about((100.0, -7.0), 1.0);
        assert_eq!(before, after);
    }

    #[test]
    fn a_box_holds_what_lies_within_it_give_or_take_its_slack() {
        let r = Rect::new(0.0, 0.0, 10.0, 10.0);
        assert!(r.holds(&Rect::new(2.0, 2.0, 6.0, 6.0), 0.0));
        assert!(!r.holds(&Rect::new(-1.0, 2.0, 6.0, 6.0), 0.0));
        assert!(r.holds(&Rect::new(-1.0, 2.0, 6.0, 6.0), 1.0));
        assert!(!r.holds(&Rect::new(0.0, 0.0, 12.0, 10.0), 1.0));
    }
}
