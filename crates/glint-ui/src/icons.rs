//! Icons, used before words. Each is a few vector strokes on a 24-unit
//! grid, rasterized on the CPU at the size and color it is shown at, and handed to
//! either renderer as a [`Picture`], so it is crisp at one texel per pixel.
//!
//! Strokes are 2 units wide with round caps, like the four-point mark.

use std::f32::consts::PI;
use std::sync::Arc;

use tiny_skia::{
    Color, FillRule, LineCap, LineJoin, Paint, Path, PathBuilder, Pixmap, Stroke, Transform,
};

use crate::scene::Picture;

/// Every icon.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Icon {
    /// Studio: a frame with an inset.
    Studio,
    /// Clips: a play triangle in a card.
    Clips,
    /// System: three sliders.
    System,
    /// The Island arrangement: a window with a capsule at its top center.
    Island,
    /// The Rail arrangement: a window with a rail down its left.
    Rail,
    /// The Docks arrangement: a window with docks under its content.
    Docks,
    /// Studio's layers panel: stacked sheets.
    Layers,
    /// Studio's inspector: a window with a column of settings at its right.
    Inspector,
    /// Close the window.
    Close,
    /// Minimize the window.
    Minimize,
    /// A square mask.
    MaskRect,
    /// A rounded mask.
    MaskRounded,
    /// A circular mask.
    MaskCircle,
    /// A chamfered mask.
    MaskChamfer,
    /// Shown.
    Visible,
    /// Hidden.
    Hidden,
    /// A cold setting: changing it restarts the encoder and empties the buffer (an
    /// emptying ring with an arrow).
    Cold,
    /// The camera.
    Camera,
    /// A folder.
    Folder,
    /// Undo.
    Undo,
    /// Redo.
    Redo,
    /// Done: confirm a step.
    Check,
    /// An image source (a framed mountain and sun).
    Image,
    /// A game, as a capture target (a crosshair in a frame).
    Target,
    /// The mic, live.
    Mic,
    /// The mic, muted.
    MicOff,
    /// A silent sound (a speaker with no waves, crossed).
    Silent,
    /// Storage (a drive).
    Disk,
    /// Frames dropped (a film strip with a gap).
    Dropped,
    /// Capture stalled (two bars, paused).
    Stalled,
    /// The camera, off.
    CameraOff,
    /// Load (a gauge): the encoder's (the System tab's performance readouts).
    Gauge,
    /// Time taken (a stopwatch): the pipeline's cost per frame.
    Stopwatch,
    /// How long something stays (an hourglass).
    Duration,
    /// Size (a diagonal double arrow).
    Size,
    /// Strength (a half-filled disc).
    Opacity,
    /// The overlay (a screen with a card in its corner).
    Overlay,
    /// Capture moved to the focused window (an arrow into a crosshair).
    Retarget,
    /// The next scene: a frame, and an arrow on from it.
    SceneNext,
    /// The previous scene: a frame, and an arrow back from it.
    ScenePrevious,
    /// Another window is focused than the captured one (a window over another).
    WrongTarget,
    /// A clip that was not written (a card, crossed).
    Failed,
    /// The save hotkey's press (a ring with a glint).
    Press,
    /// The pointer: hold keys to use it on the overlay.
    Pointer,
    /// The buffer holds a full save (a ring, filled at its heart).
    Ready,
    /// Search (a magnifier).
    Search,
    /// Not starred (a star's outline).
    Star,
    /// Starred (a filled star).
    Starred,
    /// Exports (an arrow out of a card).
    Export,
    /// Delete (a bin).
    Trash,
    /// Tags (a tag).
    Tag,
    /// Play (a triangle).
    Play,
    /// Pause (two bars).
    Pause,
    /// A track's sound (a speaker with waves).
    Speaker,
    /// Solo a track (headphones).
    Solo,
    /// An app's track, like a voice chat (a speech bubble).
    App,
    /// The game's track (a gamepad).
    Gamepad,
    /// Razor: a piece split in two at a line.
    Razor,
    /// Snapping: a magnet.
    Snap,
    /// A marker: a pin.
    Marker,
    /// The picture stretched to the frame's edges: a narrow frame, pushed out both ways.
    Stretch,
    /// A 4:3 picture: an old display's frame.
    Classic,
    /// A 21:9 picture: a wider frame.
    Ultrawide,
    /// A 32:9 picture: the widest frame.
    Superwide,
    /// A 16:9 crop: a wide frame.
    Wide,
    /// A 9:16 crop: a tall frame.
    Tall,
    /// A 1:1 crop: a square frame.
    Square,
    /// Copy the file: one card over another.
    Copy,
    /// Send to the webhook: a paper plane.
    Send,
    /// Add one more (a plus).
    Plus,
    /// One less, or slower (a minus).
    Minus,
    /// A cross dissolve: two pictures crossing (two overlapping circles).
    Dissolve,
    /// A dip to black: down to a floor and up again.
    Dip,
    /// Start with Windows: a power symbol.
    Power,
    /// A newer Glint: an arrow down onto a line.
    Update,
    /// The logs: a page of lines.
    Logs,
    /// The processor: a chip with pins.
    Processor,
    /// Memory: a module with its chips.
    Memory,
    /// Never armed: a circle, struck through.
    Ignore,
    /// Paste: a clipboard.
    Paste,
    /// The longer save: the press ring, twice.
    PressLong,
    /// Up (a chevron): a Studio layer forward.
    Up,
    /// Down (a chevron): a Studio layer back, and a list that opens below.
    Down,
    /// Left (a chevron): a Studio scene earlier in its row.
    Left,
    /// Right (a chevron): a Studio scene later in its row.
    Right,
    /// The mixer, and a track mixing several sources: three faders.
    Mixer,
    /// A display: a monitor on its stand.
    Display,
    /// An app's window: a frame under its title bar.
    Window,
    /// A solid color: a drop of paint.
    Color,
    /// Words: a capital T.
    Text,
    /// A slideshow: a picture on a stack of them.
    Slideshow,
    /// A video file: a frame with a play mark in it.
    Video,
    /// A video capture device: a box with a lens, a light and a cable.
    Device,
    /// Mirror left for right: two triangles facing across an upright line.
    MirrorAcross,
    /// Mirror upside down: two triangles facing across a level line.
    MirrorDown,
    /// Discord, a share's place: a round-eared face with two eyes.
    Discord,
    /// A short, upright video: a tall frame with a play mark in it.
    Shorts,
    /// X, a share's place: a broad stroke crossed by a thin one.
    Post,
    /// A source's lock: a padlock, its shackle over its body.
    Lock,
    /// Maximize the window: a square, as Windows draws its own.
    Maximize,
    /// Restore the maximized window: two squares, one behind, as Windows draws it.
    Restore,
    /// Full screen: four corners pointing out.
    Expand,
    /// Leave full screen: four corners pointing in.
    Contract,
    /// The library's arrangement: three lines, each shorter, as a list
    /// put in order.
    Arrange,
}

/// Follows `d` on `pb`: SVG path data in absolute commands (`M` and `L` take a
/// point, `Q` two, `C` three; `Z` closes), every number its own word.
fn trace(pb: &mut PathBuilder, d: &str) {
    let mut words = d.split_ascii_whitespace();
    while let Some(command) = words.next() {
        let mut n = [0.0f32; 6];
        let count = match command {
            "M" | "L" => 2,
            "Q" => 4,
            "C" => 6,
            _ => 0,
        };
        for v in n.iter_mut().take(count) {
            *v = words
                .next()
                .and_then(|w| w.parse().ok())
                .unwrap_or_default();
        }
        match command {
            "M" => pb.move_to(n[0], n[1]),
            "L" => pb.line_to(n[0], n[1]),
            "Q" => pb.quad_to(n[0], n[1], n[2], n[3]),
            "C" => pb.cubic_to(n[0], n[1], n[2], n[3], n[4], n[5]),
            "Z" => pb.close(),
            _ => debug_assert!(false, "{command} is not a path command"),
        }
    }
}

#[expect(
    clippy::too_many_lines,
    clippy::cognitive_complexity,
    reason = "one arm per icon, each a few strokes"
)]
fn stroke_paths(icon: Icon) -> (Vec<Path>, Vec<Path>) {
    let mut strokes = Vec::new();
    let mut fills = Vec::new();
    let mut pb = PathBuilder::new();
    let rect = |pb: &mut PathBuilder, x: f32, y: f32, w: f32, h: f32| {
        pb.move_to(x, y);
        pb.line_to(x + w, y);
        pb.line_to(x + w, y + h);
        pb.line_to(x, y + h);
        pb.close();
    };
    // A screen, a card, a frame: a box with soft corners (as the lenses have).
    let boxed = |pb: &mut PathBuilder, x: f32, y: f32, w: f32, h: f32, r: f32| {
        let k = r * 0.552_284_8;
        pb.move_to(x + r, y);
        pb.line_to(x + w - r, y);
        pb.cubic_to(x + w - r + k, y, x + w, y + r - k, x + w, y + r);
        pb.line_to(x + w, y + h - r);
        pb.cubic_to(x + w, y + h - r + k, x + w - r + k, y + h, x + w - r, y + h);
        pb.line_to(x + r, y + h);
        pb.cubic_to(x + r - k, y + h, x, y + h - r + k, x, y + h - r);
        pb.line_to(x, y + r);
        pb.cubic_to(x, y + r - k, x + r - k, y, x + r, y);
        pb.close();
    };
    // The chamfered mask a source can wear: its icon shows the cut.
    let chamfered = |pb: &mut PathBuilder, x: f32, y: f32, w: f32, h: f32, c: f32| {
        pb.move_to(x + c, y);
        pb.line_to(x + w, y);
        pb.line_to(x + w, y + h - c);
        pb.line_to(x + w - c, y + h);
        pb.line_to(x, y + h);
        pb.line_to(x, y + c);
        pb.close();
    };
    // An arc from angle `a0` to `a1` (radians, clockwise from 3 o'clock), as a run
    // of short lines continuing the current contour.
    let arc = |pb: &mut PathBuilder, (cx, cy): (f32, f32), r: f32, a0: f32, a1: f32| {
        let steps = 24;
        for i in 0..=steps {
            let a = a0 + (a1 - a0) * i as f32 / steps as f32;
            let (x, y) = (cx + r * a.cos(), cy + r * a.sin());
            if i == 0 {
                pb.move_to(x, y);
            } else {
                pb.line_to(x, y);
            }
        }
    };
    match icon {
        Icon::Studio => {
            boxed(&mut pb, 3.0, 4.0, 18.0, 16.0, 3.0);
            rect(&mut pb, 12.0, 12.0, 6.0, 5.0);
        }
        Icon::Clips => {
            boxed(&mut pb, 3.0, 5.0, 18.0, 14.0, 3.0);
            let mut tri = PathBuilder::new();
            trace(&mut tri, "M 10 9 L 15.5 12 L 10 15 Z");
            fills.extend(tri.finish());
        }
        Icon::System => {
            for (y, knob) in [(6.0, 15.0), (12.0, 8.0), (18.0, 13.0)] {
                pb.move_to(4.0, y);
                pb.line_to(20.0, y);
                let mut dot = PathBuilder::new();
                dot.push_circle(knob, y, 2.5);
                fills.extend(dot.finish());
            }
        }
        Icon::Island => {
            boxed(&mut pb, 3.0, 4.0, 18.0, 16.0, 3.0);
            let mut capsule = PathBuilder::new();
            boxed(&mut capsule, 8.0, 7.0, 8.0, 3.0, 1.5);
            fills.extend(capsule.finish());
        }
        Icon::Rail => {
            boxed(&mut pb, 3.0, 4.0, 18.0, 16.0, 3.0);
            trace(&mut pb, "M 8.5 4 L 8.5 20");
        }
        Icon::Docks => {
            boxed(&mut pb, 3.0, 4.0, 18.0, 16.0, 3.0);
            trace(&mut pb, "M 3 13.5 L 21 13.5 M 10 13.5 L 10 20");
        }
        Icon::Layers => {
            trace(&mut pb, "M 12 3.5 L 20 8 L 12 12.5 L 4 8 Z");
            for dy in [4.0, 8.0] {
                pb.move_to(4.0, 8.0 + dy);
                pb.line_to(12.0, 12.5 + dy);
                pb.line_to(20.0, 8.0 + dy);
            }
        }
        Icon::Inspector => {
            boxed(&mut pb, 3.0, 4.0, 18.0, 16.0, 3.0);
            trace(&mut pb, "M 14 4 L 14 20");
            for y in [9.0, 13.0] {
                pb.move_to(16.5, y);
                pb.line_to(18.5, y);
            }
        }
        Icon::Close => trace(&mut pb, "M 6 6 L 18 18 M 18 6 L 6 18"),
        Icon::Minimize => trace(&mut pb, "M 6 12 L 18 12"),
        Icon::MaskRect => rect(&mut pb, 5.0, 5.0, 14.0, 14.0),
        Icon::MaskRounded => {
            let (x0, y0, x1, y1, r) = (5.0, 5.0, 19.0, 19.0, 4.0);
            pb.move_to(x0 + r, y0);
            pb.line_to(x1 - r, y0);
            pb.quad_to(x1, y0, x1, y0 + r);
            pb.line_to(x1, y1 - r);
            pb.quad_to(x1, y1, x1 - r, y1);
            pb.line_to(x0 + r, y1);
            pb.quad_to(x0, y1, x0, y1 - r);
            pb.line_to(x0, y0 + r);
            pb.quad_to(x0, y0, x0 + r, y0);
            pb.close();
        }
        Icon::MaskCircle => pb.push_circle(12.0, 12.0, 7.0),
        Icon::MaskChamfer => chamfered(&mut pb, 5.0, 5.0, 14.0, 14.0, 4.5),
        Icon::Visible | Icon::Hidden => {
            trace(&mut pb, "M 3 12 Q 12 3 21 12 Q 12 21 3 12 Z");
            pb.push_circle(12.0, 12.0, 2.8);
            if icon == Icon::Hidden {
                trace(&mut pb, "M 5 19 L 19 5");
            }
        }
        Icon::Cold => {
            // Most of a ring, its gap at the top right, an arrowhead at the gap.
            let (cx, cy, r) = (12.0, 12.0, 7.5);
            let start = -PI / 2.0 + 0.5;
            let end = start + PI * 2.0 - 1.1;
            let steps = 24;
            for i in 0..=steps {
                let a = start + (end - start) * i as f32 / steps as f32;
                let (x, y) = (cx + r * a.cos(), cy + r * a.sin());
                if i == 0 {
                    pb.move_to(x, y);
                } else {
                    pb.line_to(x, y);
                }
            }
            let (ex, ey) = (cx + r * end.cos(), cy + r * end.sin());
            let mut head = PathBuilder::new();
            head.move_to(ex + 3.5, ey - 1.0);
            head.line_to(ex - 1.0, ey - 3.5);
            head.line_to(ex - 0.5, ey + 2.0);
            head.close();
            fills.extend(head.finish());
        }
        Icon::Camera => {
            boxed(&mut pb, 3.0, 7.0, 13.0, 10.0, 2.5);
            trace(&mut pb, "M 16 10.5 L 21 8 L 21 16 L 16 13.5");
        }
        Icon::Folder => trace(&mut pb, "M 3 7 L 9 7 L 11 9 L 21 9 L 21 18 L 3 18 Z"),
        Icon::Image => {
            boxed(&mut pb, 3.0, 5.0, 18.0, 14.0, 3.0);
            trace(&mut pb, "M 5 17 L 10 11 L 13.5 15 L 15.5 13 L 19 17");
            let mut sun = PathBuilder::new();
            sun.push_circle(15.5, 9.0, 1.6);
            fills.extend(sun.finish());
        }
        Icon::Target => {
            boxed(&mut pb, 3.0, 5.0, 18.0, 14.0, 3.0);
            pb.push_circle(12.0, 12.0, 3.5);
            trace(
                &mut pb,
                "M 12 6.5 L 12 8 M 12 16 L 12 17.5 M 6.5 12 L 8 12 M 16 12 L 17.5 12",
            );
        }
        Icon::Mic | Icon::MicOff => {
            trace(
                &mut pb,
                "M 9.5 6.5 Q 9.5 4 12 4 Q 14.5 4 14.5 6.5 L 14.5 11.5 Q 14.5 14 12 14",
            );
            trace(
                &mut pb,
                "Q 9.5 14 9.5 11.5 Z M 6.5 11 Q 6.5 17 12 17 Q 17.5 17 17.5 11 M 12 17",
            );
            trace(&mut pb, "L 12 20");
            if icon == Icon::MicOff {
                trace(&mut pb, "M 5 20 L 19 4");
            }
        }
        Icon::Silent => {
            trace(
                &mut pb,
                "M 4 9.5 L 7.5 9.5 L 11.5 6 L 11.5 18 L 7.5 14.5 L 4 14.5 Z M 15 9.5",
            );
            trace(&mut pb, "L 20 14.5 M 20 9.5 L 15 14.5");
        }
        Icon::Disk => {
            boxed(&mut pb, 3.0, 7.0, 18.0, 10.0, 2.5);
            trace(&mut pb, "M 3 13 L 21 13");
            let mut light = PathBuilder::new();
            light.push_circle(17.0, 15.2, 1.1);
            fills.extend(light.finish());
        }
        Icon::Dropped => {
            rect(&mut pb, 3.0, 6.0, 6.0, 12.0);
            rect(&mut pb, 15.0, 6.0, 6.0, 12.0);
            trace(&mut pb, "M 11 9 L 13 9 M 11 15 L 13 15");
        }
        Icon::Stalled | Icon::Pause => {
            let mut bars = PathBuilder::new();
            for x in [7.0, 13.5] {
                if let Some(r) = tiny_skia::Rect::from_xywh(x, 5.0, 3.5, 14.0) {
                    bars.push_rect(r);
                }
            }
            fills.extend(bars.finish());
        }
        Icon::CameraOff => {
            boxed(&mut pb, 3.0, 7.0, 13.0, 10.0, 2.5);
            trace(&mut pb, "M 16 10.5 L 21 8 L 21 16 L 16 13.5 M 4 20 L 20 4");
        }
        Icon::Gauge => {
            arc(&mut pb, (12.0, 15.0), 8.0, PI, 2.0 * PI);
            trace(&mut pb, "M 12 15 L 16.5 9.5");
            let mut hub = PathBuilder::new();
            hub.push_circle(12.0, 15.0, 1.8);
            fills.extend(hub.finish());
        }
        Icon::Stopwatch => {
            pb.push_circle(12.0, 13.5, 7.0);
            trace(
                &mut pb,
                "M 10 3.5 L 14 3.5 M 12 3.5 L 12 6.5 M 12 13.5 L 12 9.5",
            );
        }
        Icon::Duration => {
            trace(
                &mut pb,
                "M 6.5 4 L 17.5 4 L 12 12 Z M 6.5 20 L 17.5 20 L 12 12 Z",
            );
        }
        Icon::Size => {
            trace(
                &mut pb,
                "M 6 18 L 18 6 M 6 12.5 L 6 18 L 11.5 18 M 12.5 6 L 18 6 L 18 11.5",
            );
        }
        Icon::Opacity => {
            pb.push_circle(12.0, 12.0, 7.5);
            let mut half = PathBuilder::new();
            arc(&mut half, (12.0, 12.0), 7.5, -PI / 2.0, PI / 2.0);
            half.close();
            fills.extend(half.finish());
        }
        Icon::Overlay => {
            boxed(&mut pb, 3.0, 4.0, 18.0, 13.0, 3.0);
            trace(&mut pb, "M 12 17 L 12 20 M 8.5 20 L 15.5 20");
            let mut card = PathBuilder::new();
            if let Some(r) = tiny_skia::Rect::from_xywh(12.5, 10.5, 5.5, 3.5) {
                card.push_rect(r);
            }
            fills.extend(card.finish());
        }
        Icon::SceneNext => {
            boxed(&mut pb, 3.0, 6.0, 12.0, 12.0, 2.5);
            trace(&mut pb, "M 17 12 L 21 12 M 19 10 L 21 12 L 19 14");
        }
        Icon::ScenePrevious => {
            boxed(&mut pb, 9.0, 6.0, 12.0, 12.0, 2.5);
            trace(&mut pb, "M 7 12 L 3 12 M 5 10 L 3 12 L 5 14");
        }
        Icon::Retarget => {
            boxed(&mut pb, 3.0, 5.0, 18.0, 14.0, 3.0);
            pb.push_circle(15.0, 12.0, 2.5);
            trace(&mut pb, "M 6.5 12 L 10.5 12 M 8.8 10 L 10.8 12 L 8.8 14");
        }
        Icon::WrongTarget => {
            boxed(&mut pb, 3.0, 9.0, 13.0, 11.0, 2.5);
            pb.push_circle(9.5, 14.5, 2.0);
            trace(&mut pb, "M 8 9 L 8 4 L 21 4 L 21 15 L 16 15");
        }
        Icon::Failed => {
            boxed(&mut pb, 3.0, 5.0, 18.0, 14.0, 3.0);
            trace(&mut pb, "M 9.5 9.5 L 14.5 14.5 M 14.5 9.5 L 9.5 14.5");
        }
        Icon::Press => {
            pb.push_circle(11.0, 13.0, 7.0);
            let mut glint = PathBuilder::new();
            let (x, y, arm, waist) = (18.5, 5.5, 3.5, 0.9);
            glint.move_to(x, y - arm);
            glint.line_to(x + waist, y - waist);
            glint.line_to(x + arm, y);
            glint.line_to(x + waist, y + waist);
            glint.line_to(x, y + arm);
            glint.line_to(x - waist, y + waist);
            glint.line_to(x - arm, y);
            glint.line_to(x - waist, y - waist);
            glint.close();
            fills.extend(glint.finish());
        }
        Icon::Search => {
            pb.push_circle(10.5, 10.5, 5.5);
            trace(&mut pb, "M 14.5 14.5 L 19.5 19.5");
        }
        Icon::Star | Icon::Starred => {
            let mut star = PathBuilder::new();
            for i in 0..10 {
                let r = if i % 2 == 0 { 8.5 } else { 3.8 };
                let a = -PI / 2.0 + i as f32 * PI / 5.0;
                let (x, y) = (12.0 + r * a.cos(), 12.8 + r * a.sin());
                if i == 0 {
                    star.move_to(x, y);
                } else {
                    star.line_to(x, y);
                }
            }
            star.close();
            if let Some(path) = star.finish() {
                if icon == Icon::Starred {
                    fills.push(path.clone());
                }
                strokes.push(path);
            }
        }
        Icon::Export => {
            boxed(&mut pb, 3.0, 9.0, 12.0, 11.0, 2.5);
            trace(&mut pb, "M 11 13 L 20 4 M 14.5 4 L 20 4 L 20 9.5");
        }
        Icon::Trash => {
            trace(
                &mut pb,
                "M 4 7 L 20 7 M 9.5 7 L 9.5 4.5 L 14.5 4.5 L 14.5 7 M 6 7 L 7 20",
            );
            trace(
                &mut pb,
                "L 17 20 L 18 7 M 10 10.5 L 10 16.5 M 14 10.5 L 14 16.5",
            );
        }
        Icon::Mixer => {
            // Three fader slots, each knob at its own height.
            for (x, knob) in [(6.0, 14.5), (12.0, 8.5), (18.0, 12.5)] {
                pb.move_to(x, 4.0);
                pb.line_to(x, knob - 2.5);
                pb.move_to(x, knob + 2.5);
                pb.line_to(x, 20.0);
                boxed(&mut pb, x - 2.5, knob - 2.0, 5.0, 4.0, 1.5);
            }
        }
        Icon::Tag => {
            trace(&mut pb, "M 4 4 L 12 4 L 20 12 L 12 20 L 4 12 Z");
            let mut hole = PathBuilder::new();
            hole.push_circle(8.5, 8.5, 1.6);
            fills.extend(hole.finish());
        }
        Icon::Play => {
            let mut tri = PathBuilder::new();
            trace(&mut tri, "M 8 5 L 19 12 L 8 19 Z");
            fills.extend(tri.finish());
        }
        Icon::Speaker => {
            trace(
                &mut pb,
                "M 3.5 9.5 L 7 9.5 L 11 6 L 11 18 L 7 14.5 L 3.5 14.5 Z",
            );
            arc(&mut pb, (11.0, 12.0), 4.0, -0.9, 0.9);
            arc(&mut pb, (11.0, 12.0), 8.0, -0.85, 0.85);
        }
        Icon::Solo => {
            arc(&mut pb, (12.0, 13.0), 8.0, PI, 2.0 * PI);
            let mut cups = PathBuilder::new();
            for x in [3.0, 17.0] {
                if let Some(r) = tiny_skia::Rect::from_xywh(x, 13.0, 4.0, 6.5) {
                    cups.push_rect(r);
                }
            }
            fills.extend(cups.finish());
        }
        Icon::App => {
            trace(
                &mut pb,
                "M 5 5 L 19 5 L 19 15 L 12.5 15 L 8 19.5 L 8 15 L 5 15 Z",
            );
        }
        Icon::Gamepad => {
            boxed(&mut pb, 3.0, 7.5, 18.0, 10.0, 3.0);
            trace(&mut pb, "M 6.5 12.5 L 10.5 12.5 M 8.5 10.5 L 8.5 14.5");
            let mut buttons = PathBuilder::new();
            buttons.push_circle(15.0, 11.3, 1.3);
            buttons.push_circle(17.2, 13.7, 1.3);
            fills.extend(buttons.finish());
        }
        Icon::Razor => {
            boxed(&mut pb, 3.0, 8.0, 6.5, 8.0, 2.0);
            boxed(&mut pb, 14.5, 8.0, 6.5, 8.0, 2.0);
            trace(&mut pb, "M 12 3.5 L 12 20.5");
        }
        Icon::Snap => {
            trace(&mut pb, "M 6 4.5 L 6 12");
            arc(&mut pb, (12.0, 12.0), 6.0, PI, 0.0);
            pb.line_to(18.0, 4.5);
            // The poles' tips.
            for x in [6.0, 18.0] {
                pb.move_to(x - 2.5, 8.0);
                pb.line_to(x + 2.5, 8.0);
            }
        }
        Icon::Marker => {
            trace(
                &mut pb,
                "M 7 4 L 17 4 L 17 13 L 12 18 L 7 13 Z M 12 18 L 12 21",
            );
        }
        Icon::Wide => boxed(&mut pb, 3.0, 7.0, 18.0, 10.0, 2.5),
        Icon::Classic => boxed(&mut pb, 4.0, 6.0, 16.0, 12.0, 2.5),
        Icon::Ultrawide => boxed(&mut pb, 2.5, 8.0, 19.0, 8.0, 2.5),
        Icon::Superwide => boxed(&mut pb, 2.5, 9.25, 19.0, 5.5, 2.0),
        Icon::Tall => boxed(&mut pb, 7.0, 3.0, 10.0, 18.0, 2.5),
        Icon::Square => boxed(&mut pb, 5.0, 5.0, 14.0, 14.0, 2.5),
        Icon::Copy => {
            boxed(&mut pb, 9.0, 9.0, 11.0, 11.0, 2.5);
            trace(&mut pb, "M 5 15 L 5 6.5 L 6.5 5 L 15 5");
        }
        Icon::Send => {
            trace(
                &mut pb,
                "M 3.5 11 L 20.5 3.5 L 13 20.5 L 10.5 13.5 Z M 10.5 13.5 L 20.5 3.5",
            );
        }
        Icon::Up => trace(&mut pb, "M 6 14.5 L 12 8.5 L 18 14.5"),
        Icon::Down => trace(&mut pb, "M 6 9.5 L 12 15.5 L 18 9.5"),
        Icon::Left => trace(&mut pb, "M 14.5 6 L 8.5 12 L 14.5 18"),
        Icon::Right => trace(&mut pb, "M 9.5 6 L 15.5 12 L 9.5 18"),
        Icon::Plus => trace(&mut pb, "M 12 5 L 12 19 M 5 12 L 19 12"),
        Icon::Minus => trace(&mut pb, "M 5 12 L 19 12"),
        Icon::Dissolve => {
            pb.push_circle(9.0, 12.0, 6.0);
            pb.push_circle(15.0, 12.0, 6.0);
        }
        Icon::Dip => trace(&mut pb, "M 4 6 L 12 16 L 20 6 M 5 19.5 L 19 19.5"),
        Icon::Power => {
            arc(
                &mut pb,
                (12.0, 13.0),
                7.5,
                -PI / 2.0 + 0.75,
                1.5 * PI - 0.75,
            );
            trace(&mut pb, "M 12 3.5 L 12 11.5");
        }
        Icon::Update => {
            trace(
                &mut pb,
                "M 12 4 L 12 15 M 7.5 10.5 L 12 15 L 16.5 10.5 M 5 19.5 L 19 19.5",
            );
        }
        Icon::Logs => {
            boxed(&mut pb, 5.0, 3.5, 14.0, 17.0, 3.0);
            for y in [9.0, 12.5, 16.0] {
                pb.move_to(8.5, y);
                pb.line_to(15.5, y);
            }
        }
        Icon::Processor => {
            boxed(&mut pb, 6.5, 6.5, 11.0, 11.0, 2.5);
            rect(&mut pb, 10.0, 10.0, 4.0, 4.0);
            for v in [9.5, 14.5] {
                pb.move_to(v, 3.0);
                pb.line_to(v, 6.5);
                pb.move_to(v, 17.5);
                pb.line_to(v, 21.0);
                pb.move_to(3.0, v);
                pb.line_to(6.5, v);
                pb.move_to(17.5, v);
                pb.line_to(21.0, v);
            }
        }
        Icon::Memory => {
            boxed(&mut pb, 3.0, 7.0, 18.0, 8.5, 2.0);
            for x in [6.5, 10.5, 14.5] {
                rect(&mut pb, x, 9.5, 2.5, 3.5);
            }
            for x in [6.0, 10.0, 14.0, 18.0] {
                pb.move_to(x, 15.5);
                pb.line_to(x, 18.5);
            }
        }
        Icon::Stretch => {
            boxed(&mut pb, 8.5, 6.0, 7.0, 12.0, 2.0);
            trace(
                &mut pb,
                "M 5.5 9 L 2.5 12 L 5.5 15 M 18.5 9 L 21.5 12 L 18.5 15",
            );
        }
        Icon::MirrorAcross => {
            trace(
                &mut pb,
                "M 12 4 L 12 20 M 9 7 L 9 17 L 3.5 17 Z M 15 7 L 15 17 L 20.5 17 Z",
            );
        }
        Icon::MirrorDown => {
            trace(
                &mut pb,
                "M 4 12 L 20 12 M 7 9 L 17 9 L 17 3.5 Z M 7 15 L 17 15 L 17 20.5 Z",
            );
        }
        Icon::Device => {
            boxed(&mut pb, 7.0, 7.0, 14.0, 10.0, 2.5);
            pb.push_circle(12.5, 12.0, 2.5);
            trace(&mut pb, "M 7 12 L 3 12");
            let mut light = PathBuilder::new();
            light.push_circle(18.0, 9.8, 1.1);
            fills.extend(light.finish());
        }
        Icon::Discord => {
            trace(
                &mut pb,
                "M 7.5 6.5 C 10.5 5.4 13.5 5.4 16.5 6.5 C 19 9.5 20.5 13 20.5 16",
            );
            trace(&mut pb, "C 19.5 17 18 17.8 16.8 18.3 L 15.6 16.6");
            trace(
                &mut pb,
                "C 13.2 17.3 10.8 17.3 8.4 16.6 L 7.2 18.3 C 6 17.8 4.5 17 3.5 16",
            );
            trace(&mut pb, "C 3.5 13 5 9.5 7.5 6.5 Z");
            let mut eyes = PathBuilder::new();
            eyes.push_circle(9.4, 12.4, 1.5);
            eyes.push_circle(14.6, 12.4, 1.5);
            fills.extend(eyes.finish());
        }
        Icon::Shorts => {
            boxed(&mut pb, 6.5, 3.0, 11.0, 18.0, 2.5);
            let mut play = PathBuilder::new();
            trace(&mut play, "M 10 9 L 15 12 L 10 15 Z");
            fills.extend(play.finish());
        }
        Icon::Maximize => rect(&mut pb, 6.5, 6.5, 11.0, 11.0),
        Icon::Restore => {
            rect(&mut pb, 6.0, 9.0, 9.0, 9.0);
            // The one behind: its top and right edges, above and beside the front.
            trace(&mut pb, "M 9 9 L 9 6 L 18 6 L 18 15 L 15 15");
        }
        Icon::Expand => {
            for (x, y, dx, dy) in [
                (5.0, 5.0, 1.0, 1.0),
                (19.0, 5.0, -1.0, 1.0),
                (5.0, 19.0, 1.0, -1.0),
                (19.0, 19.0, -1.0, -1.0),
            ] {
                pb.move_to(x, y + 4.5 * dy);
                pb.line_to(x, y);
                pb.line_to(x + 4.5 * dx, y);
            }
        }
        Icon::Arrange => {
            for (y, w) in [(7.0, 14.0), (12.0, 10.0), (17.0, 6.0)] {
                pb.move_to(5.0, y);
                pb.line_to(5.0 + w, y);
            }
        }
        Icon::Contract => {
            for (x, y, dx, dy) in [
                (9.5, 9.5, -1.0, -1.0),
                (14.5, 9.5, 1.0, -1.0),
                (9.5, 14.5, -1.0, 1.0),
                (14.5, 14.5, 1.0, 1.0),
            ] {
                pb.move_to(x, y + 4.5 * dy);
                pb.line_to(x, y);
                pb.line_to(x + 4.5 * dx, y);
            }
        }
        Icon::Lock => {
            boxed(&mut pb, 5.0, 10.5, 14.0, 10.0, 2.5);
            // The shackle: up from the body, round over the top, down again.
            trace(
                &mut pb,
                "M 8 10.5 L 8 7.5 C 8 5.3 9.8 3.5 12 3.5 C 14.2 3.5 16 5.3 16 7.5",
            );
            trace(&mut pb, "L 16 10.5 M 12 14.5 L 12 16.5");
        }
        Icon::Post => {
            trace(
                &mut pb,
                "M 4.5 4.5 L 9 4.5 L 19.5 19.5 L 15 19.5 Z M 19 4.5 L 13.6 10.7",
            );
            trace(&mut pb, "M 10.4 13.9 L 5 19.5");
        }
        Icon::Video => {
            boxed(&mut pb, 3.0, 5.0, 18.0, 14.0, 3.0);
            let mut play = PathBuilder::new();
            trace(&mut play, "M 10 9 L 15 12 L 10 15 Z");
            fills.extend(play.finish());
        }
        Icon::Slideshow => {
            boxed(&mut pb, 3.0, 8.0, 15.0, 12.0, 2.5);
            trace(&mut pb, "M 5 18 L 9 13.5 L 12 16.5 L 13.5 15 L 16 18");
            // The one behind, its top and side.
            trace(&mut pb, "M 7 4.5 L 18.5 4.5 Q 21 4.5 21 7 L 21 16");
        }
        Icon::Text => {
            trace(
                &mut pb,
                "M 5.5 6 L 5.5 4.5 L 18.5 4.5 L 18.5 6 M 12 4.5 L 12 19.5 M 9 19.5",
            );
            trace(&mut pb, "L 15 19.5");
        }
        Icon::Color => {
            trace(
                &mut pb,
                "M 12 3.5 C 12 3.5 5.5 10.5 5.5 14.5 C 5.5 18.1 8.4 21 12 21",
            );
            trace(
                &mut pb,
                "C 15.6 21 18.5 18.1 18.5 14.5 C 18.5 10.5 12 3.5 12 3.5 Z",
            );
        }
        Icon::Window => {
            boxed(&mut pb, 3.0, 4.5, 18.0, 15.0, 2.5);
            trace(
                &mut pb,
                "M 3 9 L 21 9 M 6.5 6.75 L 7 6.75 M 9 6.75 L 9.5 6.75",
            );
        }
        Icon::Display => {
            boxed(&mut pb, 3.0, 4.5, 18.0, 12.0, 2.5);
            trace(&mut pb, "M 12 16.5 L 12 19.5 M 8 19.5 L 16 19.5");
        }
        Icon::Ignore => {
            pb.push_circle(12.0, 12.0, 8.0);
            trace(&mut pb, "M 6.5 17.5 L 17.5 6.5");
        }
        Icon::Paste => {
            boxed(&mut pb, 5.0, 5.0, 14.0, 16.0, 3.0);
            rect(&mut pb, 9.0, 3.0, 6.0, 3.5);
            trace(&mut pb, "M 8.5 12 L 15.5 12 M 8.5 15.5 L 13.5 15.5");
        }
        Icon::PressLong => {
            pb.push_circle(11.0, 13.0, 7.5);
            pb.push_circle(11.0, 13.0, 3.5);
            let mut glint = PathBuilder::new();
            let (x, y, arm, waist) = (18.5, 5.5, 3.5, 0.9);
            glint.move_to(x, y - arm);
            glint.line_to(x + waist, y - waist);
            glint.line_to(x + arm, y);
            glint.line_to(x + waist, y + waist);
            glint.line_to(x, y + arm);
            glint.line_to(x - waist, y + waist);
            glint.line_to(x - arm, y);
            glint.line_to(x - waist, y - waist);
            glint.close();
            fills.extend(glint.finish());
        }
        Icon::Ready => {
            pb.push_circle(12.0, 12.0, 7.5);
            let mut heart = PathBuilder::new();
            heart.push_circle(12.0, 12.0, 3.5);
            fills.extend(heart.finish());
        }
        Icon::Pointer => {
            trace(
                &mut pb,
                "M 6 3.5 L 6 18.5 L 10 14.8 L 12.8 20.5 L 15.2 19.4 L 12.5 13.8",
            );
            trace(&mut pb, "L 17.5 13.8 Z");
        }
        Icon::Check => trace(&mut pb, "M 5 12.5 L 10 17.5 L 19 7"),
        Icon::Undo | Icon::Redo => {
            let flip = if icon == Icon::Redo { -1.0 } else { 1.0 };
            let x = |v: f32| 12.0 + (v - 12.0) * flip;
            pb.move_to(x(8.0), 6.0);
            pb.line_to(x(4.0), 10.0);
            pb.line_to(x(8.0), 14.0);
            pb.move_to(x(4.0), 10.0);
            pb.line_to(x(14.0), 10.0);
            pb.quad_to(x(20.0), 10.0, x(20.0), 15.0);
            pb.quad_to(x(20.0), 19.0, x(14.0), 19.0);
        }
    }
    strokes.extend(pb.finish());
    (strokes, fills)
}

/// Drawn icons by icon, size and color.
type Drawn = std::collections::HashMap<(Icon, u32, [u8; 4]), Picture>;

thread_local! {
    /// Icons already drawn: a screen draws the same few dozen every frame, and
    /// rasterizing them each time cost milliseconds.
    static DRAWN: std::cell::RefCell<Drawn> = std::cell::RefCell::new(Drawn::new());
}

/// Most icons kept drawn per thread; past it the cache starts over.
const DRAWN_MAX: usize = 512;

/// `icon` at `size` physical px square, in `rgba` (straight). Its key is unique
/// to the icon, size and color. Drawn once per thread, then reused.
pub fn picture(icon: Icon, size: u32, rgba: [u8; 4]) -> Option<Picture> {
    let size = size.max(8);
    if let Some(p) = DRAWN.with_borrow(|d| d.get(&(icon, size, rgba)).cloned()) {
        return Some(p);
    }
    let drawn = draw(icon, size, rgba)?;
    DRAWN.with_borrow_mut(|d| {
        if d.len() >= DRAWN_MAX {
            d.clear();
        }
        d.insert((icon, size, rgba), drawn.clone());
    });
    Some(drawn)
}

fn draw(icon: Icon, size: u32, rgba: [u8; 4]) -> Option<Picture> {
    let size = size.max(8);
    let mut pixmap = Pixmap::new(size, size)?;
    let scale = size as f32 / 24.0;
    let transform = Transform::from_scale(scale, scale);
    let mut paint = Paint::default();
    paint.set_color(Color::from_rgba8(rgba[0], rgba[1], rgba[2], rgba[3]));
    paint.anti_alias = true;
    let stroke = Stroke {
        width: 2.0,
        line_cap: LineCap::Round,
        line_join: LineJoin::Round,
        ..Stroke::default()
    };
    let (strokes, fills) = stroke_paths(icon);
    for path in &strokes {
        pixmap.stroke_path(path, &paint, &stroke, transform, None);
    }
    for path in &fills {
        pixmap.fill_path(path, &paint, FillRule::Winding, transform, None);
    }
    let key = 0x1C0_0000_0000_0000u64
        ^ ((icon as u64) << 40)
        ^ (u64::from(size) << 32)
        ^ u64::from(u32::from_be_bytes(rgba));
    Some(straight_bgra(&pixmap, key))
}

/// A drawn pixmap (premultiplied RGBA) as a picture (straight BGRA) keyed `key`.
pub(crate) fn straight_bgra(pixmap: &Pixmap, key: u64) -> Picture {
    let bgra: Vec<u8> = pixmap
        .data()
        .as_chunks::<4>()
        .0
        .iter()
        .flat_map(|p| {
            let a = p[3];
            let un = |c: u8| {
                if a == 0 {
                    0
                } else {
                    ((u16::from(c) * 255 + u16::from(a) / 2) / u16::from(a)).min(255) as u8
                }
            };
            [un(p[2]), un(p[1]), un(p[0]), a]
        })
        .collect();
    Picture {
        key,
        width: pixmap.width(),
        height: pixmap.height(),
        bgra: Arc::from(bgra),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ALL: [Icon; 104] = [
        Icon::Arrange,
        Icon::Maximize,
        Icon::Restore,
        Icon::Expand,
        Icon::Contract,
        Icon::Lock,
        Icon::Minus,
        Icon::Dissolve,
        Icon::Dip,
        Icon::Discord,
        Icon::Shorts,
        Icon::Post,
        Icon::MirrorAcross,
        Icon::MirrorDown,
        Icon::SceneNext,
        Icon::ScenePrevious,
        Icon::Device,
        Icon::Video,
        Icon::Slideshow,
        Icon::Text,
        Icon::Color,
        Icon::Window,
        Icon::Display,
        Icon::Mixer,
        Icon::Up,
        Icon::Down,
        Icon::Left,
        Icon::Right,
        Icon::Razor,
        Icon::Snap,
        Icon::Marker,
        Icon::Stretch,
        Icon::Classic,
        Icon::Ultrawide,
        Icon::Superwide,
        Icon::Wide,
        Icon::Tall,
        Icon::Square,
        Icon::Copy,
        Icon::Send,
        Icon::Plus,
        Icon::Power,
        Icon::Update,
        Icon::Logs,
        Icon::Processor,
        Icon::Memory,
        Icon::Ignore,
        Icon::Paste,
        Icon::PressLong,
        Icon::Search,
        Icon::Star,
        Icon::Starred,
        Icon::Export,
        Icon::Trash,
        Icon::Tag,
        Icon::Play,
        Icon::Pause,
        Icon::Speaker,
        Icon::Solo,
        Icon::App,
        Icon::Gamepad,
        Icon::Ready,
        Icon::Gauge,
        Icon::Stopwatch,
        Icon::Duration,
        Icon::Size,
        Icon::Opacity,
        Icon::Overlay,
        Icon::Retarget,
        Icon::WrongTarget,
        Icon::Failed,
        Icon::Press,
        Icon::Pointer,
        Icon::Target,
        Icon::Mic,
        Icon::MicOff,
        Icon::Silent,
        Icon::Disk,
        Icon::Dropped,
        Icon::Stalled,
        Icon::CameraOff,
        Icon::Image,
        Icon::Check,
        Icon::Studio,
        Icon::Clips,
        Icon::System,
        Icon::Island,
        Icon::Rail,
        Icon::Docks,
        Icon::Layers,
        Icon::Inspector,
        Icon::Close,
        Icon::Minimize,
        Icon::MaskRect,
        Icon::MaskRounded,
        Icon::MaskCircle,
        Icon::MaskChamfer,
        Icon::Visible,
        Icon::Hidden,
        Icon::Cold,
        Icon::Camera,
        Icon::Folder,
        Icon::Undo,
        Icon::Redo,
    ];

    #[test]
    fn a_traced_path_is_the_builder_calls_it_names() {
        let mut traced = PathBuilder::new();
        trace(
            &mut traced,
            "M 1 2 L 3.5 -4 Q 5 6 7 8 C 1 2 3 4 5 6 Z M 9 9 L 10 10",
        );
        let mut built = PathBuilder::new();
        built.move_to(1.0, 2.0);
        built.line_to(3.5, -4.0);
        built.quad_to(5.0, 6.0, 7.0, 8.0);
        built.cubic_to(1.0, 2.0, 3.0, 4.0, 5.0, 6.0);
        built.close();
        built.move_to(9.0, 9.0);
        built.line_to(10.0, 10.0);
        assert_eq!(traced.finish(), built.finish());
    }

    #[test]
    fn every_icon_has_ink_and_a_key_of_its_own() {
        let mut keys = std::collections::HashSet::new();
        for icon in ALL {
            let p = picture(icon, 20, [255, 255, 255, 255]).expect("drawn");
            let ink: u32 = p
                .bgra
                .as_chunks::<4>()
                .0
                .iter()
                .map(|px| u32::from(px[3]))
                .sum();
            assert!(ink > 255 * 8, "{icon:?} has {ink}");
            assert!(keys.insert(p.key), "{icon:?} shares a key");
        }
        let a = picture(Icon::Close, 20, [255, 0, 0, 255]).expect("drawn");
        let b = picture(Icon::Close, 40, [255, 0, 0, 255]).expect("drawn");
        assert_ne!(a.key, b.key);
    }
}
