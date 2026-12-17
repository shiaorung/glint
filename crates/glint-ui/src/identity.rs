//! Glint's mark: a four-point glint caught on the rim of the buffer ring,
//! the moment of the catch-the-moment sequence. One geometry, in a unit square,
//! feeds the SVG in `design/identity/` and every raster use (tray icon, app).
//!
//! The ring opens where the glint sits, so the two read as one shape even at 16 px.

use std::f64::consts::{FRAC_PI_2, TAU};
use std::fmt::Write;

use glint_core::tokens::{Color, Theme, Tokens};

/// One path command in unit space (0..1, y down).
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Cmd {
    /// Start a subpath.
    Move(f64, f64),
    /// Straight segment.
    Line(f64, f64),
    /// Cubic Bezier: two controls and the end point.
    Cubic(f64, f64, f64, f64, f64, f64),
    /// Close the subpath.
    Close,
}

/// Ring center, radius and stroke width.
const RING: (f64, f64, f64, f64) = (0.47, 0.53, 0.33, 0.085);
/// Where the glint sits on the ring, in turns from 12 o'clock, clockwise.
const GLINT_TURN: f64 = 0.125;
/// Half the angular gap the ring leaves for the glint, in turns.
const GAP_TURN: f64 = 0.075;
/// Glint arm lengths: tall like a lens flare, narrower across.
const ARM_LONG: f64 = 0.24;
const ARM_SHORT: f64 = 0.15;
/// How far the concave sides pull toward the center (0 straight, 1 pinched shut).
const PINCH: f64 = 0.78;
/// The mark's centre of weight in its unit square: the ring weighs low and left, the
/// glint high and right. An icon puts it on its middle.
const WEIGHT: (f64, f64) = (0.4814, 0.5186);

/// The mark as fill-only path commands (non-zero winding).
pub fn mark() -> Vec<Cmd> {
    let mut cmds = ring_with_gap();
    cmds.extend(glint());
    cmds
}

fn point_on(radius: f64, turn: f64) -> (f64, f64) {
    let a = turn * TAU - FRAC_PI_2;
    (RING.0 + radius * a.cos(), RING.1 + radius * a.sin())
}

/// The ring as a filled band from the gap's end, around, to the gap's start.
fn ring_with_gap() -> Vec<Cmd> {
    let (outer, inner) = (RING.2 + RING.3 / 2.0, RING.2 - RING.3 / 2.0);
    let start = GLINT_TURN + GAP_TURN;
    let sweep = 1.0 - 2.0 * GAP_TURN;
    let mut cmds = Vec::new();
    let (x, y) = point_on(outer, start);
    cmds.push(Cmd::Move(x, y));
    arc(&mut cmds, outer, start, sweep);
    let (x, y) = point_on(inner, start + sweep);
    cmds.push(Cmd::Line(x, y));
    arc(&mut cmds, inner, start + sweep, -sweep);
    cmds.push(Cmd::Close);
    cmds
}

/// Appends a circular arc around the ring center, split into quarter-turn cubics.
fn arc(cmds: &mut Vec<Cmd>, radius: f64, from_turn: f64, sweep_turn: f64) {
    let segments = (sweep_turn.abs() * 4.0).ceil().max(1.0) as u32;
    let step = sweep_turn * TAU / f64::from(segments);
    let k = 4.0 / 3.0 * (step / 4.0).tan();
    for i in 0..segments {
        let a0 = from_turn * TAU - FRAC_PI_2 + step * f64::from(i);
        let a1 = a0 + step;
        let (x0, y0) = (RING.0 + radius * a0.cos(), RING.1 + radius * a0.sin());
        let (x1, y1) = (RING.0 + radius * a1.cos(), RING.1 + radius * a1.sin());
        cmds.push(Cmd::Cubic(
            x0 - k * radius * a0.sin(),
            y0 + k * radius * a0.cos(),
            x1 + k * radius * a1.sin(),
            y1 - k * radius * a1.cos(),
            x1,
            y1,
        ));
    }
}

/// The four-point glint, centered on the ring at `GLINT_TURN`, with concave sides.
fn glint() -> Vec<Cmd> {
    let (cx, cy) = point_on(RING.2, GLINT_TURN);
    let tips = [
        (cx, cy - ARM_LONG),
        (cx + ARM_SHORT, cy),
        (cx, cy + ARM_LONG),
        (cx - ARM_SHORT, cy),
    ];
    let mut cmds = vec![Cmd::Move(tips[0].0, tips[0].1)];
    for i in 0..4 {
        let (ax, ay) = tips[i];
        let (bx, by) = tips[(i + 1) % 4];
        // Both controls pulled toward the center: a quadratic curve, written as cubic.
        let (mx, my) = ((ax + bx) / 2.0, (ay + by) / 2.0);
        let (qx, qy) = (mx + (cx - mx) * PINCH, my + (cy - my) * PINCH);
        cmds.push(Cmd::Cubic(
            ax + (qx - ax) * 2.0 / 3.0,
            ay + (qy - ay) * 2.0 / 3.0,
            bx + (qx - bx) * 2.0 / 3.0,
            by + (qy - by) * 2.0 / 3.0,
            bx,
            by,
        ));
    }
    cmds.push(Cmd::Close);
    cmds
}

/// The ring in the mark's unit square: its center, radius and width, where it starts
/// after the glint's gap (turns from 12 o'clock, clockwise) and how far it goes.
pub fn ring() -> ((f64, f64), f64, f64, f64, f64) {
    (
        (RING.0, RING.1),
        RING.2,
        RING.3,
        GLINT_TURN + GAP_TURN,
        1.0 - 2.0 * GAP_TURN,
    )
}

/// The glint in the mark's unit square: its center, and its half width and height.
pub fn glint_box() -> ((f64, f64), (f64, f64)) {
    (point_on(RING.2, GLINT_TURN), (ARM_SHORT, ARM_LONG))
}

/// How far the glint's concave sides pull toward its centre (0 straight, 1 pinched
/// shut).
pub fn glint_pinch() -> f64 {
    PINCH
}

/// The glint as a path centred on `center`, its half width and half height `arms`
/// (Convergence's star is the mark's own).
pub fn glint_path(center: (f64, f64), arms: (f64, f64)) -> Option<tiny_skia::Path> {
    let ((cx, cy), (short, long)) = glint_box();
    let (kx, ky) = (arms.0 / short, arms.1 / long);
    let p = |x: f64, y: f64| {
        (
            ((x - cx) * kx + center.0) as f32,
            ((y - cy) * ky + center.1) as f32,
        )
    };
    let mut pb = tiny_skia::PathBuilder::new();
    for cmd in glint() {
        match cmd {
            Cmd::Move(x, y) => {
                let (x, y) = p(x, y);
                pb.move_to(x, y);
            }
            Cmd::Line(x, y) => {
                let (x, y) = p(x, y);
                pb.line_to(x, y);
            }
            Cmd::Cubic(a, b, c, d, e, f) => {
                let ((a, b), (c, d), (e, f)) = (p(a, b), p(c, d), p(e, f));
                pb.cubic_to(a, b, c, d, e, f);
            }
            Cmd::Close => pb.close(),
        }
    }
    pb.finish()
}

/// Glints already drawn, by side and color.
type Drawn = Vec<((u32, [u8; 4]), crate::scene::Picture)>;

thread_local! {
    /// The glint, drawn once per size and color (the intro draws it every frame).
    static GLINTS: std::cell::RefCell<Drawn> = const { std::cell::RefCell::new(Vec::new()) };
}

/// The glint alone, `side` px square (its height fills it), in `rgba` (straight).
pub fn glint_picture(side: u32, rgba: [u8; 4]) -> Option<crate::scene::Picture> {
    let side = side.max(8);
    if let Some(p) = GLINTS.with_borrow(|g| {
        g.iter()
            .find(|(k, _)| *k == (side, rgba))
            .map(|(_, p)| p.clone())
    }) {
        return Some(p);
    }
    let mut pixmap = tiny_skia::Pixmap::new(side, side)?;
    let (short, long) = glint_box().1;
    let half = f64::from(side) / 2.0;
    let path = glint_path((half, half), (short / long * half, half))?;
    let mut paint = tiny_skia::Paint::default();
    paint.set_color_rgba8(rgba[0], rgba[1], rgba[2], rgba[3]);
    paint.anti_alias = true;
    pixmap.fill_path(
        &path,
        &paint,
        tiny_skia::FillRule::Winding,
        tiny_skia::Transform::identity(),
        None,
    );
    let key =
        0x61_1A70_0000_0000u64 ^ (u64::from(side) << 32) ^ u64::from(u32::from_be_bytes(rgba));
    let picture = crate::icons::straight_bgra(&pixmap, key);
    GLINTS.with_borrow_mut(|g| {
        if g.len() >= 8 {
            g.clear();
        }
        g.push(((side, rgba), picture.clone()));
    });
    Some(picture)
}

/// The mark as SVG, filled with `color` (`#RRGGBB`), on a `size`-unit viewBox.
pub fn svg(color: &str, size: f64) -> String {
    let mut d = String::new();
    let f = |v: f64| format!("{:.3}", v * size);
    for cmd in mark() {
        let _ = match cmd {
            Cmd::Move(x, y) => write!(d, "M{} {}", f(x), f(y)),
            Cmd::Line(x, y) => write!(d, "L{} {}", f(x), f(y)),
            Cmd::Cubic(a, b, c, e, x, y) => {
                write!(d, "C{} {} {} {} {} {}", f(a), f(b), f(c), f(e), f(x), f(y))
            }
            Cmd::Close => write!(d, "Z"),
        };
    }
    format!(
        "<svg xmlns=\"http://www.w3.org/2000/svg\" viewBox=\"0 0 {s} {s}\" width=\"{s}\" height=\"{s}\">\n  \
         <path fill=\"{color}\" fill-rule=\"nonzero\" d=\"{d}\"/>\n</svg>\n",
        s = size
    )
}

/// The mark as a tiny-skia path in the `size` px square at `(x, y)`, its weight on
/// the square's middle, so an icon holds it balanced.
pub fn path(x: f32, y: f32, size: f32) -> Option<tiny_skia::Path> {
    let mut pb = tiny_skia::PathBuilder::new();
    let (x, y) = (
        x + ((0.5 - WEIGHT.0) as f32) * size,
        y + ((0.5 - WEIGHT.1) as f32) * size,
    );
    let p = |v: f64, o: f32| o + v as f32 * size;
    for cmd in mark() {
        match cmd {
            Cmd::Move(a, b) => pb.move_to(p(a, x), p(b, y)),
            Cmd::Line(a, b) => pb.line_to(p(a, x), p(b, y)),
            Cmd::Cubic(a, b, c, d, e, f) => {
                pb.cubic_to(p(a, x), p(b, y), p(c, x), p(d, y), p(e, x), p(f, y));
            }
            Cmd::Close => pb.close(),
        }
    }
    pb.finish()
}

/// The app icon's plate: a rounded square in the dark background behind the
/// mark, so the lime keeps its contrast on a light Start menu as on a dark one.
/// Corner radius and the mark's inset, as fractions of the icon's side.
const PLATE_RADIUS: f32 = 0.22;
const PLATE_INSET: f32 = 0.10;

/// The app icon, `size` pixels square: the mark in the dark accent on its plate
/// (the Start menu shortcut and Settings > Apps; the programs carry no icon).
pub fn app_icon(tokens: &Tokens, size: u32) -> Option<tiny_skia::Pixmap> {
    let mut pixmap = tiny_skia::Pixmap::new(size, size)?;
    let side = size as f32;
    let fill = |pixmap: &mut tiny_skia::Pixmap, path: &tiny_skia::Path, c: Color| {
        let mut paint = tiny_skia::Paint::default();
        paint.set_color_rgba8(c.r, c.g, c.b, 255);
        paint.anti_alias = true;
        pixmap.fill_path(
            path,
            &paint,
            tiny_skia::FillRule::Winding,
            tiny_skia::Transform::identity(),
            None,
        );
    };
    fill(
        &mut pixmap,
        &rounded_square(side, side * PLATE_RADIUS)?,
        tokens.palette(Theme::Dark).bg,
    );
    let inset = side * PLATE_INSET;
    fill(
        &mut pixmap,
        &path(inset, inset, side - 2.0 * inset)?,
        tokens.accent(Theme::Dark),
    );
    Some(pixmap)
}

/// A square of side `side` at the origin with corners of radius `r`.
fn rounded_square(side: f32, r: f32) -> Option<tiny_skia::Path> {
    // The control distance that makes a cubic a quarter circle.
    let k = r * 0.552_284_8;
    let mut pb = tiny_skia::PathBuilder::new();
    pb.move_to(r, 0.0);
    pb.line_to(side - r, 0.0);
    pb.cubic_to(side - r + k, 0.0, side, r - k, side, r);
    pb.line_to(side, side - r);
    pb.cubic_to(side, side - r + k, side - r + k, side, side - r, side);
    pb.line_to(r, side);
    pb.cubic_to(r - k, side, 0.0, side - r + k, 0.0, side - r);
    pb.line_to(0.0, r);
    pb.cubic_to(0.0, r - k, r - k, 0.0, r, 0.0);
    pb.close();
    pb.finish()
}

/// Angle helper used by tests: the glint sits on the ring's upper right.
#[cfg(test)]
fn glint_angle_deg() -> f64 {
    (GLINT_TURN * TAU - FRAC_PI_2).to_degrees()
}

#[cfg(test)]
mod tests {
    use super::{WEIGHT, app_icon, glint_angle_deg, mark, path, svg};
    use glint_core::tokens::{Theme, Tokens};

    #[test]
    fn the_app_icon_is_the_lime_mark_on_a_dark_plate_with_clear_corners() {
        let tokens = Tokens::builtin();
        let icon = app_icon(&tokens, 64).expect("icon");
        let at = |x: u32, y: u32| icon.pixel(x, y).expect("pixel");
        assert_eq!(at(0, 0).alpha(), 0, "rounded corner");
        let bg = tokens.palette(Theme::Dark).bg;
        let plate = at(32, 4);
        assert_eq!(
            (plate.red(), plate.green(), plate.blue(), plate.alpha()),
            (bg.r, bg.g, bg.b, 255)
        );
        let lime = tokens.accent(Theme::Dark);
        let lit = icon
            .pixels()
            .iter()
            .filter(|p| {
                p.alpha() == 255 && (p.red(), p.green(), p.blue()) == (lime.r, lime.g, lime.b)
            })
            .count();
        assert!(lit > 64 * 64 / 12, "the mark shows: {lit} pixels");
    }

    /// The weight the icons centre is where the mark weighs, and they centre it.
    #[test]
    fn an_icon_holds_the_mark_by_its_weight() {
        let side = 1024u32;
        let weigh = |pixmap: &tiny_skia::Pixmap| {
            let (mut m, mut mx, mut my) = (0.0, 0.0, 0.0);
            for (i, px) in pixmap.pixels().iter().enumerate() {
                let w = f64::from(px.alpha());
                m += w;
                mx += w * (f64::from(i as u32 % side) + 0.5);
                my += w * (f64::from(i as u32 / side) + 0.5);
            }
            (mx / m / f64::from(side), my / m / f64::from(side))
        };
        let mut pixmap = tiny_skia::Pixmap::new(side, side).expect("pixmap");
        let paint = tiny_skia::Paint::default();
        let drawn = path(0.0, 0.0, side as f32).expect("path");
        let held = drawn.bounds();
        pixmap.fill_path(
            &drawn,
            &paint,
            tiny_skia::FillRule::Winding,
            tiny_skia::Transform::identity(),
            None,
        );
        let (x, y) = weigh(&pixmap);
        assert!(
            (x - 0.5).abs() < 0.001 && (y - 0.5).abs() < 0.001,
            "({x}, {y})"
        );
        assert!(held.left() > 0.0 && held.top() > 0.0, "{held:?}");
        assert!(held.right() < side as f32 && held.bottom() < side as f32);
        // The constant itself: the unshifted mark weighs there.
        let ox = ((WEIGHT.0 - 0.5) * f64::from(side)) as f32;
        let oy = ((WEIGHT.1 - 0.5) * f64::from(side)) as f32;
        let mut raw = tiny_skia::Pixmap::new(side, side).expect("pixmap");
        raw.fill_path(
            &path(ox, oy, side as f32).expect("path"),
            &paint,
            tiny_skia::FillRule::Winding,
            tiny_skia::Transform::identity(),
            None,
        );
        let (x, y) = weigh(&raw);
        assert!(
            (x - WEIGHT.0).abs() < 0.001 && (y - WEIGHT.1).abs() < 0.001,
            "({x}, {y})"
        );
    }

    #[test]
    fn stays_inside_the_unit_square() {
        for cmd in mark() {
            let coords: Vec<f64> = match cmd {
                super::Cmd::Move(x, y) | super::Cmd::Line(x, y) => vec![x, y],
                super::Cmd::Cubic(a, b, c, d, e, f) => vec![a, b, c, d, e, f],
                super::Cmd::Close => vec![],
            };
            assert!(coords.iter().all(|v| (0.0..=1.0).contains(v)), "{cmd:?}");
        }
        assert!(glint_angle_deg() < 0.0, "upper right");
    }

    #[test]
    fn committed_svg_matches_the_geometry() {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../design/identity/glint-mark.svg");
        let committed = std::fs::read_to_string(path)
            .unwrap_or_default()
            .replace("\r\n", "\n");
        let accent = glint_core::tokens::Tokens::builtin().accent(glint_core::tokens::Theme::Dark);
        assert_eq!(
            committed,
            svg(&accent.to_hex(), 64.0),
            "design/identity/glint-mark.svg is stale: run `glint-lab identity design/identity`"
        );
    }
}
