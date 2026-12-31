//! CPU rendering of a [`Scene`] for motion sheets. Deterministic on any OS and
//! needs no GPU, so sheet goldens never depend on a driver.
//!
//! Glass is the window's material: once the sky and the scene's backdrop
//! are drawn, they are blurred (at a quarter of the size, as the GPU's chain does),
//! and each lens reads that through `crate::lens`, bent along its edge, tinted and
//! lit, in linear light. Without a backdrop (the overlay, over a game) glass is its
//! tint, rim and edges. The shadow is stepped. Positions, sizes, opacities and timing
//! are exact.

use std::f32::consts::{FRAC_PI_2, TAU};

use glint_core::tokens::{Color as TokenColor, OverlayLight, Theme, Tokens};
use tiny_skia::{
    Color, FillRule, GradientStop, LinearGradient, Mask, Paint, Path, PathBuilder, Pixmap,
    PixmapPaint, Point, RadialGradient, SpreadMode, Stroke, Transform,
};

use crate::motion::GlintSample;
use crate::scene::{Clip, Edge, Fade, Ink, Item, Light, Picture, Rect, Scene, Surface, Tone, Turn};

mod intro;

#[cfg(feature = "text")]
type Glyphs<'a> = Option<&'a mut crate::text::Fonts>;
#[cfg(not(feature = "text"))]
type Glyphs<'a> = Option<&'a mut ()>;

/// Draws `scene` into `pixmap` through `transform` (stage pixels to pixmap pixels).
/// Text needs fonts: see [`draw_scene_with_text`].
pub fn draw_scene(
    pixmap: &mut Pixmap,
    scene: &Scene,
    tokens: &Tokens,
    theme: Theme,
    transform: Transform,
) {
    draw_page(pixmap, scene, tokens, theme, transform, &mut None);
}

/// The app's page: the sky, the backdrop over it, and the items over the backdrop
/// blurred, with `glyphs` for their text.
fn draw_page(
    pixmap: &mut Pixmap,
    scene: &Scene,
    tokens: &Tokens,
    theme: Theme,
    transform: Transform,
    glyphs: &mut Glyphs<'_>,
) {
    draw_sky(pixmap, scene, tokens, theme, transform);
    draw_list(
        pixmap,
        &scene.backdrop,
        tokens,
        theme,
        transform,
        glyphs,
        Over::Page,
    );
    // Each scene within it is drawn only over its own part of the page.
    let within = scene.insets.iter().map(|i| {
        let k = i.scale as f32;
        let at = transform.pre_translate(i.x as f32, i.y as f32);
        (&i.scene, at.pre_scale(k, k), i.within)
    });
    for (inner, at, shown) in within.clone() {
        let whole = pixmap.clone();
        draw_list(
            pixmap,
            &inner.backdrop,
            tokens,
            theme,
            at,
            glyphs,
            Over::Page,
        );
        keep_outside(pixmap, &whole, shown, transform);
    }
    let mut back = Backdrop::new(pixmap, tokens, transform);
    back.pointer = scene.pointer;
    let mut items = |pixmap: &mut Pixmap, scene: &Scene, at: Transform| {
        draw_faded(
            pixmap,
            &scene.items,
            &scene.fades,
            tokens,
            theme,
            at,
            glyphs,
            Over::Glass(&back),
        );
    };
    for (inner, at, shown) in within {
        let whole = pixmap.clone();
        items(pixmap, inner, at);
        keep_outside(pixmap, &whole, shown, transform);
    }
    items(pixmap, scene, transform);
}

/// Puts back what was `before` everywhere but within `r`.
fn keep_outside(pixmap: &mut Pixmap, before: &Pixmap, r: Rect, at: Transform) {
    let across = |x: f64| (at.tx + x as f32 * at.sx).round() as i64;
    let down = |y: f64| (at.ty + y as f32 * at.sy).round() as i64;
    let (x0, x1) = (across(r.x), across(r.x + r.w));
    let (y0, y1) = (down(r.y), down(r.y + r.h));
    let stride = pixmap.width() as usize * 4;
    let rows = pixmap.data_mut().chunks_exact_mut(stride);
    for (y, (row, was)) in rows.zip(before.data().chunks_exact(stride)).enumerate() {
        let inside = (y0..y1).contains(&(y as i64));
        let (from, to) = if inside { (x0, x1) } else { (0, 0) };
        let at = |x: i64| (x.clamp(0, stride as i64 / 4) * 4) as usize;
        row[..at(from)].copy_from_slice(&was[..at(from)]);
        row[at(to)..].copy_from_slice(&was[at(to)..]);
    }
}

/// What a list of items is drawn over.
#[derive(Clone, Copy)]
enum Over<'a> {
    /// A clear layer (the overlay's, which this raster draws for real): items blend
    /// as tiny-skia blends them, in sRGB.
    Clear,
    /// The app's page, its backdrop (Studio's canvas) not yet blurred.
    Page,
    /// The app's page, read by its glass through its blurred backdrop.
    Glass(&'a Backdrop),
}

impl<'a> Over<'a> {
    /// The blurred backdrop glass and frost read, once there is one.
    fn backdrop(self) -> Option<&'a Backdrop> {
        match self {
            Over::Glass(back) => Some(back),
            Over::Clear | Over::Page => None,
        }
    }

    /// The app's page: where the window's blend depends on what is under an item
    /// (a shade, a faded picture, a fading run), it is laid as the window lays it,
    /// so the two agree.
    fn window(self) -> bool {
        !matches!(self, Over::Clear)
    }

    /// How a faded picture is laid over it, `on_picture` or on the page.
    fn lay(self, tokens: &Tokens, theme: Theme, on_picture: bool) -> Lay {
        match self {
            Over::Clear => Lay::Srgb,
            Over::Page | Over::Glass(_) if on_picture => Lay::Light(None),
            Over::Page | Over::Glass(_) => {
                Lay::Light(Some(crate::blend::luminance(tokens.palette(theme).ground)))
            }
        }
    }
}

/// How a faded picture is laid.
#[derive(Clone, Copy)]
enum Lay {
    /// As tiny-skia lays it, in sRGB.
    Srgb,
    /// As the window lays it (`glass.wgsl` kind 8), in linear light: where it lies on
    /// the page (of this luminance), each pixel's coverage corrected to read as the
    /// snapshots' blend over it; on another picture, as light mixes.
    Light(Option<f64>),
}

/// Like [`draw_scene`], with text. Glyphs are drawn at one device pixel per
/// physical pixel of their run, so `transform`'s scale should match the runs'.
#[cfg(feature = "text")]
pub fn draw_scene_with_text(
    pixmap: &mut Pixmap,
    scene: &Scene,
    tokens: &Tokens,
    theme: Theme,
    transform: Transform,
    fonts: &mut crate::text::Fonts,
) {
    draw_page(pixmap, scene, tokens, theme, transform, &mut Some(fonts));
}

/// Like [`draw_items`], with text: the overlay's frames, on a transparent pixmap.
#[cfg(feature = "text")]
pub fn draw_items_with_text(
    pixmap: &mut Pixmap,
    scene: &Scene,
    tokens: &Tokens,
    theme: Theme,
    transform: Transform,
    fonts: &mut crate::text::Fonts,
) {
    let mut glyphs = Some(fonts);
    draw_faded(
        pixmap,
        &scene.items,
        &scene.fades,
        tokens,
        theme,
        transform,
        &mut glyphs,
        Over::Clear,
    );
}

/// Draws only the items, over whatever is already in `pixmap`. The overlay uses
/// this on a transparent pixmap: the game is its backdrop.
pub fn draw_items(
    pixmap: &mut Pixmap,
    scene: &Scene,
    tokens: &Tokens,
    theme: Theme,
    transform: Transform,
) {
    draw_faded(
        pixmap,
        &scene.items,
        &scene.fades,
        tokens,
        theme,
        transform,
        &mut None,
        Over::Clear,
    );
}

/// An ink's color and strength in the theme.
pub fn ink(tokens: &Tokens, theme: Theme, ink: Ink) -> (TokenColor, f64) {
    let p = tokens.palette(theme);
    match ink {
        Ink::Primary => (p.text_primary, 1.0),
        Ink::Secondary => (p.text_secondary, 1.0),
        Ink::Accent => (tokens.accent(theme), 1.0),
        Ink::OnAccent => (p.on_accent, 1.0),
        Ink::Fill => (p.fill, p.fill_alpha),
        Ink::Well => (p.well, p.well_alpha),
        Ink::Line => (p.line, p.line_alpha),
        Ink::Background => (p.bg, 1.0),
        Ink::Theatre => (tokens.look.theatre, 1.0),
        Ink::Close => (p.close, 1.0),
        Ink::OnClose => (p.on_close, 1.0),
        Ink::Halo => (p.halo, 1.0),
        Ink::Glacier => (p.glacier, 1.0),
    }
}

/// What text in `ink` stands on: its fill for text on the accent or the close
/// button, otherwise the theme's ground.
pub fn ground(tokens: &Tokens, theme: Theme, ink: Ink) -> TokenColor {
    let p = tokens.palette(theme);
    match ink {
        Ink::OnAccent => tokens.accent(theme),
        Ink::OnClose => p.close,
        Ink::Primary
        | Ink::Secondary
        | Ink::Accent
        | Ink::Fill
        | Ink::Well
        | Ink::Line
        | Ink::Background
        | Ink::Theatre
        | Ink::Close
        | Ink::Halo
        | Ink::Glacier => p.ground,
    }
}

/// What a flat fill in `ink` mostly lies on, for the window's blend:
/// text's ground, but the background's own ink shows only over a picture
/// (a scrim, a crop's shade), so it lies on a picture's middle tone.
pub fn under(tokens: &Tokens, theme: Theme, ink: Ink) -> TokenColor {
    match ink {
        Ink::Background => tokens.palette(theme).picture,
        Ink::Primary
        | Ink::Secondary
        | Ink::Accent
        | Ink::OnAccent
        | Ink::Fill
        | Ink::Well
        | Ink::Line
        | Ink::Theatre
        | Ink::Close
        | Ink::OnClose
        | Ink::Halo
        | Ink::Glacier => ground(tokens, theme, ink),
    }
}

/// How much of a flat ink the window lays down at `alpha`. The window
/// blends in linear light and the snapshots in sRGB, where a faint fill reads far
/// fainter: the night's 14 % white wash is about 3 % in linear light. Its coverage
/// is corrected as a glyph's edge is, so it reads as the snapshots show
/// it over what it mostly lies on ([`under`]).
pub fn window_alpha(tokens: &Tokens, theme: Theme, which: Ink, alpha: f64) -> f64 {
    let (c, strength) = ink(tokens, theme, which);
    crate::blend::cover(
        (strength * alpha).clamp(0.0, 1.0),
        crate::blend::luminance(c),
        crate::blend::luminance(under(tokens, theme, which)),
    )
}

/// The device-pixel grid `transform` draws on, unless it turns or skews.
fn grid(transform: Transform) -> Option<crate::pixel::Grid> {
    (transform.kx == 0.0 && transform.ky == 0.0).then(|| {
        crate::pixel::Grid::new(
            (f64::from(transform.tx), f64::from(transform.ty)),
            (f64::from(transform.sx), f64::from(transform.sy)),
        )
    })
}

/// `r` grown `k` times about its middle, its edges on whole device pixels as the
/// window draws them.
fn snapped(transform: Transform, r: Rect, k: f64) -> Rect {
    grid(transform).map_or_else(
        || {
            let (cx, cy) = r.center();
            Rect::centered(cx, cy, r.w * k, r.h * k)
        },
        |g| g.snap_scaled(r, k),
    )
}

/// A paint of the gradient through `stops` from `from` to `to`, padded past its
/// ends; `None` where tiny-skia finds no gradient (the two points meet).
fn linear(from: (f32, f32), to: (f32, f32), stops: Vec<GradientStop>) -> Option<Paint<'static>> {
    LinearGradient::new(
        Point::from_xy(from.0, from.1),
        Point::from_xy(to.0, to.1),
        stops,
        SpreadMode::Pad,
        Transform::identity(),
    )
    .map(|shader| Paint {
        shader,
        ..Paint::default()
    })
}

/// A band: `edge` at both ends, `peak` halfway.
fn peaked(edge: Color, peak: Color) -> Vec<GradientStop> {
    vec![
        GradientStop::new(0.0, edge),
        GradientStop::new(0.5, peak),
        GradientStop::new(1.0, edge),
    ]
}

/// A rectangle with all four corners rounded by `radius`.
fn rounded_path(rect: Rect, radius: f64) -> Option<Path> {
    let r = radius.min(rect.w / 2.0).min(rect.h / 2.0) as f32;
    let (x0, y0) = (rect.x as f32, rect.y as f32);
    let (x1, y1) = ((rect.x + rect.w) as f32, (rect.y + rect.h) as f32);
    // Circular quarters from cubic Beziers.
    let k = r * 0.552_284_8;
    let mut pb = PathBuilder::new();
    pb.move_to(x0 + r, y0);
    pb.line_to(x1 - r, y0);
    pb.cubic_to(x1 - r + k, y0, x1, y0 + r - k, x1, y0 + r);
    pb.line_to(x1, y1 - r);
    pb.cubic_to(x1, y1 - r + k, x1 - r + k, y1, x1 - r, y1);
    pb.line_to(x0 + r, y1);
    pb.cubic_to(x0 + r - k, y1, x0, y1 - r + k, x0, y1 - r);
    pb.line_to(x0, y0 + r);
    pb.cubic_to(x0, y0 + r - k, x0 + r - k, y0, x0 + r, y0);
    pb.close();
    pb.finish()
}

/// A picture item, faded as `lay` says.
#[expect(clippy::too_many_arguments, reason = "one picture item's fields")]
fn draw_picture(
    pixmap: &mut Pixmap,
    transform: Transform,
    rect: Rect,
    (chamfer, radius): (f64, f64),
    picture: &Picture,
    opacity: f64,
    blur: f64,
    clip: Option<Clip>,
    (uv, turn, lay): ([f64; 4], Option<&Turn>, Lay),
) {
    if opacity <= 0.0 || picture.width == 0 || picture.height == 0 {
        return;
    }
    let path = if chamfer <= 0.0 && radius > 0.0 {
        rounded_path(rect, radius)
    } else {
        chamfer_path(rect, chamfer, 1.0)
    };
    let Some(path) = path else {
        return;
    };
    // BGRA to premultiplied RGBA.
    let mut rgba = vec![0u8; picture.bgra.len() / 4 * 4];
    for (out, p) in rgba
        .as_chunks_mut::<4>()
        .0
        .iter_mut()
        .zip(picture.bgra.as_chunks::<4>().0)
    {
        let a = u16::from(p[3]);
        let pre = |c: u8| ((u16::from(c) * a + 127) / 255) as u8;
        *out = [pre(p[2]), pre(p[1]), pre(p[0]), p[3]];
    }
    let Some(mut image) = tiny_skia::IntSize::from_wh(picture.width, picture.height)
        .and_then(|size| Pixmap::from_vec(rgba, size))
    else {
        return;
    };
    if blur >= 0.5 {
        // The radius is in stage px; the picture is blurred in its own pixels.
        let k = f64::from(picture.width) / rect.w.max(1.0);
        box_blur(&mut image, (blur * k).round() as usize);
    }
    // The part `uv` names across the rect (a mirror's runs backward, so its scale
    // is negative).
    let (pw, ph) = (f64::from(picture.width), f64::from(picture.height));
    let span = |a: f64, b: f64| {
        let d = b - a;
        if d.abs() < 1e-9 { 1e-9 } else { d }
    };
    let (sx, sy) = (
        rect.w / (pw * span(uv[0], uv[2])),
        rect.h / (ph * span(uv[1], uv[3])),
    );
    let fit = Transform::from_row(
        sx as f32,
        0.0,
        0.0,
        sy as f32,
        (rect.x - uv[0] * pw * sx) as f32,
        (rect.y - uv[1] * ph * sy) as f32,
    );
    // Faded, as the window lays it: drawn whole on a layer of its own,
    // then mixed in per pixel.
    let as_window = match lay {
        Lay::Light(ground) if opacity < 0.999 => Some(ground),
        Lay::Srgb | Lay::Light(_) => None,
    };
    let paint = Paint {
        shader: tiny_skia::Pattern::new(
            image.as_ref(),
            SpreadMode::Pad,
            tiny_skia::FilterQuality::Bilinear,
            if as_window.is_some() {
                1.0
            } else {
                opacity.clamp(0.0, 1.0) as f32
            },
            fit,
        ),
        anti_alias: true,
        ..Paint::default()
    };
    let turned = turning(transform, turn);
    let (target, origin) = match as_window {
        Some(_) => {
            let Some(at) = landing(pixmap, &path, turned) else {
                return;
            };
            let Some(layer) = Pixmap::new(at.2, at.3) else {
                return;
            };
            (Some(layer), at)
        }
        None => (None, (0, 0, pixmap.width(), pixmap.height())),
    };
    let shift = |t: Transform| t.post_translate(-(origin.0 as f32), -(origin.1 as f32));
    // Cut to its frame too, where it has one: the frame does not turn.
    let mask = clip.and_then(|c| {
        let frame = rounded_path(c.rect, c.radius)?;
        let mut mask = tiny_skia::Mask::new(origin.2, origin.3)?;
        mask.fill_path(&frame, FillRule::Winding, true, shift(transform));
        Some(mask)
    });
    match (target, as_window) {
        (Some(mut layer), Some(ground)) => {
            layer.fill_path(
                &path,
                &paint,
                FillRule::Winding,
                shift(turned),
                mask.as_ref(),
            );
            lay_picture(pixmap, &layer, (origin.0, origin.1), opacity, ground);
        }
        _ => pixmap.fill_path(&path, &paint, FillRule::Winding, turned, mask.as_ref()),
    }
}

/// Where `path` drawn through `transform` lands in `pixmap`, in whole device pixels
/// within it: left, top, width, height. `None` where it lands nowhere.
fn landing(pixmap: &Pixmap, path: &Path, transform: Transform) -> Option<(u32, u32, u32, u32)> {
    let b = path.clone().transform(transform)?.bounds();
    let x0 = b.left().floor().clamp(0.0, pixmap.width() as f32) as u32;
    let y0 = b.top().floor().clamp(0.0, pixmap.height() as f32) as u32;
    let x1 = b.right().ceil().clamp(0.0, pixmap.width() as f32) as u32;
    let y1 = b.bottom().ceil().clamp(0.0, pixmap.height() as f32) as u32;
    (x1 > x0 && y1 > y0).then_some((x0, y0, x1 - x0, y1 - y0))
}

/// `layer` (a picture alone, drawn whole, its corner at `at` in `pixmap`) laid over
/// `pixmap` as the window lays a picture (`glass.wgsl` kind 8): each pixel's
/// coverage, `opacity` of it, corrected for its luminance over a ground of luminance
/// `ground` where there is one (`blend::cover`), mixed in linear light.
fn lay_picture(
    pixmap: &mut Pixmap,
    layer: &Pixmap,
    at: (u32, u32),
    opacity: f64,
    ground: Option<f64>,
) {
    let lut = to_linear_lut();
    let (w, x0, y0) = (layer.width() as usize, at.0 as usize, at.1 as usize);
    let src = layer.data();
    let span = (
        (x0 as i64, (x0 + w) as i64),
        (y0 as i64, y0 as i64 + i64::from(layer.height())),
    );
    each_pixel(pixmap, span.0, span.1, |(fx, fy), px| {
        let i = ((fy as usize - y0) * w + (fx as usize - x0)) * 4;
        let p = &src[i..i + 4];
        let a = u32::from(p[3]);
        if a == 0 {
            return;
        }
        // Straight color, in linear light.
        let c: [f32; 3] =
            std::array::from_fn(|ch| lut[((u32::from(p[ch]) * 255 + a / 2) / a).min(255) as usize]);
        let mut k = f64::from(p[3]) / 255.0 * opacity;
        if let Some(ground) = ground.filter(|_| k < 0.999) {
            let lum = 0.2126 * c[0] + 0.7152 * c[1] + 0.0722 * c[2];
            k = crate::blend::cover(k, f64::from(lum), ground);
        }
        blend(px, c, k as f32);
    });
}

/// `path` (through `transform`) in `color` (linear) laid over `pixmap` as the window
/// lays a flat ink: its coverage `alpha` of the way, mixed in linear light.
fn lay_flat(pixmap: &mut Pixmap, path: &Path, transform: Transform, color: [f32; 3], alpha: f32) {
    let Some((x0, y0, w, h)) = landing(pixmap, path, transform) else {
        return;
    };
    let Some(mut mask) = Mask::new(w, h) else {
        return;
    };
    let shifted = transform.post_translate(-(x0 as f32), -(y0 as f32));
    mask.fill_path(path, FillRule::Winding, true, shifted);
    let covered = mask.data();
    let (x0, y0, w) = (x0 as usize, y0 as usize, w as usize);
    let span = (
        (x0 as i64, (x0 + w) as i64),
        (y0 as i64, (y0 + h as usize) as i64),
    );
    each_pixel(pixmap, span.0, span.1, |(fx, fy), px| {
        let c = covered[(fy as usize - y0) * w + (fx as usize - x0)];
        if c > 0 {
            blend(px, color, alpha * f32::from(c) / 255.0);
        }
    });
}

/// `transform` after turning by `turn`, if any: the item is drawn, then turned.
fn turning(transform: Transform, turn: Option<&Turn>) -> Transform {
    turn.map_or(transform, |t| {
        transform.pre_concat(Transform::from_rotate_at(
            t.degrees as f32,
            t.pivot.0 as f32,
            t.pivot.1 as f32,
        ))
    })
}

/// The glass's shadow under a rounded `rect` (a lens at `scale`, or Studio's canvas):
/// a few offset, widening, faint copies stand in for a blur. `cut`: none falls
/// under the shape itself, for glass that is see-through (no backdrop to cover
/// it, the overlay's): a shadow is cast outward. `contact`: the share of
/// the near shadow its surface sits on.
#[expect(clippy::too_many_arguments, reason = "a shadow's shape and strength")]
fn draw_shadow(
    pixmap: &mut Pixmap,
    tokens: &Tokens,
    theme: Theme,
    transform: Transform,
    (rect, radius): (Rect, f64),
    (scale, contact): (f64, f64),
    opacity: f64,
    cut: bool,
) {
    let gt = tokens.glass_theme(theme);
    let (cx, cy) = rect.center();
    let rect = Rect::centered(cx, cy, rect.w * scale, rect.h * scale);
    let color = linear_of(gt.shadow_color);
    // The far shadow and the near one, as the GPU draws them.
    for (geo, strength) in [
        (&tokens.glass.shadow, gt.shadow),
        (&tokens.glass.contact, gt.contact * contact),
    ] {
        soft_shadow(
            pixmap,
            transform,
            (rect, radius * scale, cut),
            geo,
            color,
            (strength * opacity) as f32,
        );
    }
}

/// One soft shadow under `rect`, pixel by pixel and in linear light, by the GPU's
/// formula (`glass.wgsl`, kind 0): the rounded rect moved down and grown by the
/// geometry, its edge blurred over `blur`.
fn soft_shadow(
    pixmap: &mut Pixmap,
    transform: Transform,
    (rect, radius, cut): (Rect, f64, bool),
    geo: &glint_core::tokens::ShadowGeometry,
    color: [f32; 3],
    strength: f32,
) {
    let s = f64::from(transform.sx.abs().max(1e-3));
    if strength <= 0.0 || rect.w <= 0.0 || rect.h <= 0.0 {
        return;
    }
    let (cx, cy) = rect.center();
    let (dcx, dcy) = (
        cx * f64::from(transform.sx) + f64::from(transform.tx),
        cy * f64::from(transform.sy) + f64::from(transform.ty) + geo.offset_y * s,
    );
    let spread = geo.spread * s;
    let half = (rect.w * s / 2.0 + spread, rect.h * s / 2.0 + spread);
    if half.0 <= 0.0 || half.1 <= 0.0 {
        return;
    }
    let r = radius * s + spread.max(0.0);
    // The caster itself, where its shadow is cut away.
    let caster = (
        cx * f64::from(transform.sx) + f64::from(transform.tx),
        cy * f64::from(transform.sy) + f64::from(transform.ty),
        (rect.w * s / 2.0, rect.h * s / 2.0),
        radius * s,
    );
    let blur = (geo.blur * s).max(1.0);
    let reach = blur / 2.0 + 1.0;
    let (pw, ph) = (pixmap.width() as i64, pixmap.height() as i64);
    let x0 = ((dcx - half.0 - reach).floor() as i64).clamp(0, pw);
    let x1 = ((dcx + half.0 + reach).ceil() as i64).clamp(0, pw);
    let y0 = ((dcy - half.1 - reach).floor() as i64).clamp(0, ph);
    let y1 = ((dcy + half.1 + reach).ceil() as i64).clamp(0, ph);
    each_pixel(pixmap, (x0, x1), (y0, y1), |(fx, fy), px| {
        let d = -crate::lens::edge((fx - dcx, fy - dcy), half, r).inset;
        let mut a = (1.0 - smoothstep(-blur * 0.5, blur * 0.5, d)) as f32 * strength;
        if cut {
            let (ccx, ccy, chalf, cr) = caster;
            let inside = crate::lens::edge((fx - ccx, fy - ccy), chalf, cr).inset;
            a *= (0.5 - inside).clamp(0.0, 1.0) as f32;
        }
        if a > 0.0 {
            blend(px, color, a);
        }
    });
}

/// Calls `paint((x, y), pixel)` for each pixel of `pixmap` in columns `x0..x1` and
/// rows `y0..y1` (already within it), `(x, y)` the pixel's middle, its rows in bands
/// across threads ([`par_bands`]).
fn each_pixel(
    pixmap: &mut Pixmap,
    (x0, x1): (i64, i64),
    (y0, y1): (i64, i64),
    paint: impl Fn((f64, f64), &mut [u8; 4]) + Sync,
) {
    if x0 >= x1 || y0 >= y1 {
        return;
    }
    let stride = pixmap.width() as usize * 4;
    let (x0, x1, y0, y1) = (x0 as usize, x1 as usize, y0 as usize, y1 as usize);
    let rows = &mut pixmap.data_mut()[y0 * stride..y1 * stride];
    par_bands(rows, stride, (x1 - x0) * (y1 - y0) * 4, |at, band| {
        for (i, line) in band.chunks_exact_mut(stride).enumerate() {
            let fy = (y0 + at + i) as f64 + 0.5;
            for (x, px) in (x0..x1).zip(line[x0 * 4..x1 * 4].as_chunks_mut::<4>().0) {
                paint((x as f64 + 0.5, fy), px);
            }
        }
    });
}

/// `color` over `px`, `a` of it, in linear light, as the window blends.
fn blend(px: &mut [u8; 4], color: [f32; 3], a: f32) {
    let (lut, out) = (to_linear_lut(), to_srgb_lut());
    for ch in 0..3 {
        let under = lut[usize::from(px[ch])];
        px[ch] = to_srgb_u8(out, color[ch] * a + under * (1.0 - a));
    }
    let under_a = f32::from(px[3]) / 255.0;
    px[3] = ((a + under_a * (1.0 - a)) * 255.0).round() as u8;
}

#[cfg(feature = "text")]
#[expect(clippy::too_many_arguments, reason = "one text item's fields")]
fn draw_text(
    pixmap: &mut Pixmap,
    transform: Transform,
    fonts: &mut crate::text::Fonts,
    x: f64,
    y: f64,
    run: &crate::text::TextRun,
    color: TokenColor,
    alpha: f64,
) {
    if alpha <= 0.0 {
        return;
    }
    let mut origin = Point::from_xy(x as f32, y as f32);
    transform.map_point(&mut origin);
    // On its way to the size it was shaped for, a scene's words are drawn stretched.
    let stretch = transform.sx / run.scale;
    let still = (stretch - 1.0).abs() < crate::text::SHAPED_FOR;
    for glyph in &run.glyphs {
        let Some(mask) = fonts.mask(glyph.key) else {
            continue;
        };
        if mask.width == 0 || mask.height == 0 {
            continue;
        }
        let premul = |c: u8, a: u8| ((u16::from(c) * u16::from(a) + 127) / 255) as u8;
        let data: Vec<u8> = mask
            .alpha
            .iter()
            .flat_map(|a| {
                let a = ((f64::from(*a) * alpha).round() as u16).min(255) as u8;
                [
                    premul(color.r, a),
                    premul(color.g, a),
                    premul(color.b, a),
                    a,
                ]
            })
            .collect();
        let Some(image) = tiny_skia::IntSize::from_wh(mask.width, mask.height)
            .and_then(|size| Pixmap::from_vec(data, size))
        else {
            continue;
        };
        let (dx, dy) = (glyph.x + mask.left, glyph.y - mask.top);
        let (at, paint, to) = if still {
            let at = (origin.x.round() as i32 + dx, origin.y.round() as i32 + dy);
            (at, PixmapPaint::default(), Transform::identity())
        } else {
            let paint = PixmapPaint {
                quality: tiny_skia::FilterQuality::Bilinear,
                ..PixmapPaint::default()
            };
            let to = Transform::from_translate(origin.x, origin.y).pre_scale(stretch, stretch);
            ((dx, dy), paint, to)
        };
        pixmap.draw_pixmap(at.0, at.1, image.as_ref(), &paint, to, None);
    }
}

/// Draws `items`, each run a [`Fade`] covers faded toward its edge. The
/// GPU fades each item of the run over what is under it, in linear light. Over the
/// app's page (a backdrop) the run is drawn over a copy of the page and mixed back
/// in linear light, which is the same but where the run's items overlap inside
/// the edge; without one (the overlay), on a clear layer of its own.
#[expect(
    clippy::too_many_arguments,
    reason = "draw_list's inputs, and the fades"
)]
fn draw_faded(
    pixmap: &mut Pixmap,
    items: &[Item],
    fades: &[Fade],
    tokens: &Tokens,
    theme: Theme,
    transform: Transform,
    glyphs: &mut Glyphs<'_>,
    over: Over<'_>,
) {
    let mut at = 0;
    for fade in fades {
        let from = fade.from.clamp(at, items.len());
        let to = fade.to.clamp(from, items.len());
        draw_list(
            pixmap,
            &items[at..from],
            tokens,
            theme,
            transform,
            glyphs,
            over,
        );
        let run = &items[from..to];
        if fade.edge.strength > 0.0 && over.window() {
            // Over the app's page the run is drawn over a copy of it and mixed back
            // in, row by row, in linear light: what the window does, fading each
            // item of the run over what is under it.
            let mut layer = pixmap.clone();
            draw_list(&mut layer, run, tokens, theme, transform, glyphs, over);
            mix_rows(pixmap, &layer, fade.edge, transform);
            at = to;
            continue;
        }
        match Pixmap::new(pixmap.width(), pixmap.height()) {
            Some(mut layer) if fade.edge.strength > 0.0 => {
                draw_list(&mut layer, run, tokens, theme, transform, glyphs, over);
                fade_rows(&mut layer, fade.edge, transform);
                pixmap.draw_pixmap(
                    0,
                    0,
                    layer.as_ref(),
                    &PixmapPaint::default(),
                    Transform::identity(),
                    None,
                );
            }
            _ => draw_list(pixmap, run, tokens, theme, transform, glyphs, over),
        }
        at = to;
    }
    draw_list(pixmap, &items[at..], tokens, theme, transform, glyphs, over);
}

/// `layer` (the page with a run drawn over it) mixed into `pixmap` (the page) row by
/// row, as far as `edge` lets it show at each row's middle on the stage, in linear
/// light.
fn mix_rows(pixmap: &mut Pixmap, layer: &Pixmap, edge: Edge, transform: Transform) {
    let (sy, ty) = (f64::from(transform.sy), f64::from(transform.ty));
    if sy == 0.0 {
        return;
    }
    let (lin, out) = (to_linear_lut(), to_srgb_lut());
    let width = pixmap.width() as usize * 4;
    let rows = pixmap.data_mut().chunks_exact_mut(width);
    for (y, (row, over)) in rows.zip(layer.data().chunks_exact(width)).enumerate() {
        let k = edge.alpha((y as f64 + 0.5 - ty) / sy).clamp(0.0, 1.0) as f32;
        if k >= 1.0 {
            row.copy_from_slice(over);
            continue;
        }
        if k <= 0.0 {
            continue;
        }
        for (px, o) in row
            .as_chunks_mut::<4>()
            .0
            .iter_mut()
            .zip(over.as_chunks::<4>().0)
        {
            for ch in 0..3 {
                let (a, b) = (lin[usize::from(px[ch])], lin[usize::from(o[ch])]);
                px[ch] = to_srgb_u8(out, a + (b - a) * k);
            }
            let (a, b) = (f32::from(px[3]), f32::from(o[3]));
            px[3] = (a + (b - a) * k).round() as u8;
        }
    }
}

/// Fades a layer's rows toward `edge`, read at each row's middle on the stage.
fn fade_rows(layer: &mut Pixmap, edge: Edge, transform: Transform) {
    let width = layer.width() as usize * 4;
    let (sy, ty) = (f64::from(transform.sy), f64::from(transform.ty));
    if sy == 0.0 {
        return;
    }
    for (y, row) in layer.data_mut().chunks_exact_mut(width).enumerate() {
        let k = edge.alpha((y as f64 + 0.5 - ty) / sy);
        if k >= 1.0 {
            continue;
        }
        for v in row.iter_mut() {
            *v = (f64::from(*v) * k).round() as u8;
        }
    }
}

#[expect(clippy::too_many_lines, reason = "one arm per item kind")]
fn draw_list(
    pixmap: &mut Pixmap,
    items: &[Item],
    tokens: &Tokens,
    theme: Theme,
    transform: Transform,
    glyphs: &mut Glyphs<'_>,
    over: Over<'_>,
) {
    #[cfg(not(feature = "text"))]
    let _ = glyphs;
    let back = over.backdrop();
    for item in items {
        match item {
            Item::Fill {
                rect,
                radius,
                ink: which,
                opacity,
                stroke,
                turn,
                ..
            } => {
                let (c, strength) = ink(tokens, theme, *which);
                if *opacity <= 0.0 {
                    continue;
                }
                let rect = if turn.is_some() {
                    *rect
                } else {
                    snapped(transform, *rect, 1.0)
                };
                let Some(path) = lens_path(rect, *radius, 1.0) else {
                    continue;
                };
                let transform = turning(transform, turn.as_ref());
                let paint = solid(c, strength * opacity);
                let line = Stroke {
                    width: *stroke as f32,
                    ..Stroke::default()
                };
                if *which == Ink::Background && over.window() {
                    // A shade over a picture takes its light away, in linear light in
                    // both renderers, so they agree whatever the picture.
                    let shape = if *stroke > 0.0 {
                        let scale = tiny_skia::PathStroker::compute_resolution_scale(&transform);
                        path.stroke(&line, scale)
                    } else {
                        Some(path)
                    };
                    if let Some(shape) = shape {
                        let alpha = window_alpha(tokens, theme, *which, *opacity) as f32;
                        lay_flat(pixmap, &shape, transform, linear_of(c), alpha);
                    }
                } else if *stroke > 0.0 {
                    pixmap.stroke_path(&path, &paint, &line, transform, None);
                } else {
                    pixmap.fill_path(&path, &paint, FillRule::Winding, transform, None);
                }
            }
            Item::Line {
                x0,
                y0,
                x1,
                y1,
                width,
                ink: which,
                opacity,
                ..
            } => {
                let (c, strength) = ink(tokens, theme, *which);
                // Level and plumb lines land on whole pixels, as the window's do.
                let (x0, y0, x1, y1, width) = if y0 == y1 {
                    let r = snapped(
                        transform,
                        Rect::new(x0.min(*x1), y0 - width / 2.0, (x1 - x0).abs(), *width),
                        1.0,
                    );
                    let y = r.y + r.h / 2.0;
                    (r.x, y, r.x + r.w, y, r.h)
                } else if x0 == x1 {
                    let r = snapped(
                        transform,
                        Rect::new(x0 - width / 2.0, y0.min(*y1), *width, (y1 - y0).abs()),
                        1.0,
                    );
                    let x = r.x + r.w / 2.0;
                    (x, r.y, x, r.y + r.h, r.w)
                } else {
                    (*x0, *y0, *x1, *y1, *width)
                };
                let mut pb = PathBuilder::new();
                pb.move_to(x0 as f32, y0 as f32);
                pb.line_to(x1 as f32, y1 as f32);
                if *opacity > 0.0
                    && let Some(path) = pb.finish()
                {
                    let line = Stroke {
                        width: width as f32,
                        ..Stroke::default()
                    };
                    pixmap.stroke_path(
                        &path,
                        &solid(c, strength * opacity),
                        &line,
                        transform,
                        None,
                    );
                }
            }
            Item::Image {
                rect,
                chamfer,
                radius,
                picture,
                opacity,
                blur,
                clip,
                uv,
                turn,
                on_picture,
                ..
            } => draw_picture(
                pixmap,
                transform,
                if turn.is_some() {
                    *rect
                } else {
                    snapped(transform, *rect, 1.0)
                },
                (*chamfer, *radius),
                picture,
                *opacity,
                *blur,
                clip.map(|c| Clip {
                    rect: snapped(transform, c.rect, 1.0),
                    ..c
                }),
                (*uv, turn.as_ref(), over.lay(tokens, theme, *on_picture)),
            ),
            Item::Shadow {
                rect,
                radius,
                opacity,
                ..
            } => draw_shadow(
                pixmap,
                tokens,
                theme,
                transform,
                (snapped(transform, *rect, 1.0), *radius),
                (1.0, 0.0),
                *opacity,
                false,
            ),
            Item::Bloom {
                rect,
                radius,
                reach,
                colors,
                opacity,
                ..
            } => draw_bloom(
                pixmap,
                tokens,
                theme,
                transform,
                snapped(transform, *rect, 1.0),
                (*radius, *reach),
                colors,
                *opacity,
            ),
            #[cfg(feature = "text")]
            Item::Text {
                x,
                y,
                run,
                ink: which,
                opacity,
                ..
            } => {
                let (c, strength) = ink(tokens, theme, *which);
                if let Some(fonts) = glyphs.as_deref_mut() {
                    draw_text(pixmap, transform, fonts, *x, *y, run, c, strength * opacity);
                }
            }
            Item::Glass {
                rect,
                radius,
                surface,
                opacity,
                scale,
                brightness,
                glint,
                ..
            } => draw_glass(
                pixmap,
                tokens,
                theme,
                transform,
                back,
                // Grown and snapped here, so its edges land as the window's do.
                Glass {
                    rect: snapped(transform, *rect, *scale),
                    radius: *radius * scale,
                    surface: *surface,
                    opacity: *opacity,
                    scale: 1.0,
                    brightness: *brightness,
                    glint: *glint,
                },
            ),
            Item::Rim {
                rect,
                radius,
                turn,
                strength,
                comet,
                comet_intensity,
                opacity,
                ..
            } => draw_rim(
                pixmap,
                tokens,
                theme,
                transform,
                Rim {
                    rect: snapped(transform, *rect, 1.0),
                    radius: *radius,
                    turn: *turn,
                    strength: *strength,
                    comet: *comet,
                    comet_intensity: *comet_intensity,
                    opacity: *opacity,
                },
            ),
            Item::Ring {
                cx,
                cy,
                radius,
                width,
                opacity,
                scale,
                glint_turn,
                glint_intensity,
                glint_tail,
                ..
            } => draw_ring(
                pixmap,
                tokens,
                theme,
                transform,
                Ring {
                    cx: *cx,
                    cy: *cy,
                    radius: radius * scale,
                    width: *width,
                    opacity: *opacity,
                    glint_turn: *glint_turn,
                    glint_intensity: *glint_intensity,
                    glint_tail: *glint_tail,
                },
            ),
            Item::Arc {
                cx,
                cy,
                radius,
                width,
                start_turn,
                sweep_turn,
                opacity,
                ..
            } => {
                if *opacity > 0.0
                    && let Some(path) = arc_path(*cx, *cy, *radius, *start_turn, *sweep_turn)
                {
                    let paint = solid(tokens.accent(theme), *opacity);
                    let stroke = Stroke {
                        width: *width as f32,
                        line_cap: tiny_skia::LineCap::Round,
                        ..Stroke::default()
                    };
                    pixmap.stroke_path(&path, &paint, &stroke, transform, None);
                }
            }
            Item::Thumb {
                rect,
                radius,
                blur,
                opacity,
                scale,
                ..
            } => draw_thumb(
                pixmap,
                tokens,
                theme,
                transform,
                snapped(transform, *rect, *scale),
                *radius * scale,
                *blur,
                *opacity,
                1.0,
            ),
            Item::Frost {
                rect,
                radius,
                opacity,
                ..
            } => {
                if let Some(back) = back {
                    draw_frost(pixmap, transform, back, *rect, *radius, *opacity);
                }
            }
            Item::Light { light, opacity, .. } => {
                draw_light(pixmap, tokens, theme, transform, light, *opacity);
            }
            Item::Intro { part, opacity, .. } => {
                intro::draw(pixmap, tokens, transform, part, *opacity);
            }
        }
    }
}

/// Frost (`glass.wgsl` kind 11 does the same): the blurred backdrop over `rect`,
/// `opacity` of it over what is there.
fn draw_frost(
    pixmap: &mut Pixmap,
    transform: Transform,
    back: &Backdrop,
    rect: Rect,
    radius: f64,
    opacity: f64,
) {
    if opacity <= 0.0 {
        return;
    }
    let s = f64::from(transform.sx.abs().max(1e-3));
    let (cx, cy) = rect.center();
    let (dcx, dcy) = (
        cx * f64::from(transform.sx) + f64::from(transform.tx),
        cy * f64::from(transform.sy) + f64::from(transform.ty),
    );
    let half = (rect.w * s / 2.0, rect.h * s / 2.0);
    if half.0 <= 0.0 || half.1 <= 0.0 {
        return;
    }
    let radius = (radius * s).min(half.0.min(half.1));
    let (pw, ph) = (pixmap.width() as i64, pixmap.height() as i64);
    let x0 = ((dcx - half.0 - 1.0).floor() as i64).clamp(0, pw);
    let x1 = ((dcx + half.0 + 1.0).ceil() as i64).clamp(0, pw);
    let y0 = ((dcy - half.1 - 1.0).floor() as i64).clamp(0, ph);
    let y1 = ((dcy + half.1 + 1.0).ceil() as i64).clamp(0, ph);
    each_pixel(pixmap, (x0, x1), (y0, y1), |(fx, fy), px| {
        // The rounded rectangle's signed distance, as `sd_round` in the shader.
        let (qx, qy) = (
            (fx - dcx).abs() - (half.0 - radius),
            (fy - dcy).abs() - (half.1 - radius),
        );
        let outside = (qx.max(0.0).powi(2) + qy.max(0.0).powi(2)).sqrt();
        let d = outside + qx.max(qy).min(0.0) - radius;
        let cover = ((0.5 - d).clamp(0.0, 1.0) * opacity.min(1.0)) as f32;
        if cover > 0.0 {
            blend(px, back.sample(fx, fy), cover);
        }
    });
}

fn color(c: TokenColor, alpha: f64) -> Color {
    Color::from_rgba8(c.r, c.g, c.b, (alpha.clamp(0.0, 1.0) * 255.0).round() as u8)
}

fn white(alpha: f64) -> Color {
    Color::from_rgba8(255, 255, 255, (alpha.clamp(0.0, 1.0) * 255.0).round() as u8)
}

/// The glass rim's light: white turned `share` of the way to the cool light's glow.
fn rim_light(tokens: &Tokens, theme: Theme, alpha: f64) -> Color {
    let glow = tokens.palette(theme).glow;
    let share = tokens.glass_theme(theme).rim_light.clamp(0.0, 1.0);
    let ch = |v: u8| (255.0 + (f64::from(v) - 255.0) * share).round() as u8;
    Color::from_rgba8(
        ch(glow.r),
        ch(glow.g),
        ch(glow.b),
        (alpha.clamp(0.0, 1.0) * 255.0).round() as u8,
    )
}

fn solid(c: TokenColor, alpha: f64) -> Paint<'static> {
    let mut paint = Paint::default();
    paint.set_color(color(c, alpha));
    paint.anti_alias = true;
    paint
}

fn draw_sky(
    pixmap: &mut Pixmap,
    scene: &Scene,
    tokens: &Tokens,
    theme: Theme,
    transform: Transform,
) {
    // The sky has no fine detail: it is drawn at a quarter of the device size and
    // scaled up smoothly, which keeps goldens quick without changing what they show.
    let device = f64::from(transform.sx.abs().max(1e-3));
    let (w, h) = (scene.width * device, scene.height * device);
    let (sw, sh) = (
        (w / SKY_STEP).ceil().max(1.0) as u32,
        (h / SKY_STEP).ceil().max(1.0) as u32,
    );
    let Some(mut small) = Pixmap::new(sw, sh) else {
        return;
    };
    let lights = crate::sky::lights(tokens, theme, scene.sky.time);
    let colors = crate::sky::colors(tokens, theme, &scene.sky);
    // A sample is a few exponentials: weighed as sixteen elements.
    let work = small.data().len() * 16;
    par_rows(small.data_mut(), sw as usize * 4, work, |y, line| {
        let v = (y as f64 + 0.5) / f64::from(sh);
        let ground = crate::sky::gradient(tokens, theme, &colors, v);
        for (x, px) in line.chunks_mut(4).enumerate() {
            let u = (x as f64 + 0.5) / f64::from(sw);
            let c = crate::sky::light_over(tokens, theme, &colors, &lights, ground, u, v);
            px[0] = (c[0] * 255.0).round().clamp(0.0, 255.0) as u8;
            px[1] = (c[1] * 255.0).round().clamp(0.0, 255.0) as u8;
            px[2] = (c[2] * 255.0).round().clamp(0.0, 255.0) as u8;
            px[3] = 255;
        }
    });
    let paint = PixmapPaint {
        quality: tiny_skia::FilterQuality::Bilinear,
        ..PixmapPaint::default()
    };
    let to_device = Transform::from_scale((w / f64::from(sw)) as f32, (h / f64::from(sh)) as f32)
        .post_translate(transform.tx, transform.ty);
    // In one pass: a band of its own rows moves where tiny-skia samples by a rounding
    // wherever the scale is not a power of two, a level off here and there.
    pixmap.draw_pixmap(0, 0, small.as_ref(), &paint, to_device, None);
}

/// Device pixels per sky sample in the CPU raster.
const SKY_STEP: f64 = 4.0;

/// A lens: `rect` scaled by `scale` about its center, every corner rounded by
/// `radius` (scaled too).
pub fn lens_path(rect: Rect, radius: f64, scale: f64) -> Option<Path> {
    let (cx, cy) = rect.center();
    let (w, h) = (rect.w * scale, rect.h * scale);
    if w <= 0.0 || h <= 0.0 {
        return None;
    }
    rounded_path(Rect::centered(cx, cy, w, h), radius * scale)
}

/// A rectangle with its top-left and bottom-right corners cut: a source's chamfered
/// mask (pictures only; the interface itself is lenses).
pub fn chamfer_path(rect: Rect, chamfer: f64, scale: f64) -> Option<Path> {
    let (cx, cy) = rect.center();
    let (w, h) = (rect.w * scale, rect.h * scale);
    let r = Rect::centered(cx, cy, w, h);
    if w <= 0.0 || h <= 0.0 {
        return None;
    }
    let c = (chamfer * scale).min(w / 2.0).min(h / 2.0);
    let (x0, y0, x1, y1) = (
        r.x as f32,
        r.y as f32,
        (r.x + r.w) as f32,
        (r.y + r.h) as f32,
    );
    let c = c as f32;
    let mut pb = PathBuilder::new();
    pb.move_to(x0 + c, y0);
    pb.line_to(x1, y0);
    pb.line_to(x1, y1 - c);
    pb.line_to(x1 - c, y1);
    pb.line_to(x0, y1);
    pb.line_to(x0, y0 + c);
    pb.close();
    pb.finish()
}

#[derive(Clone, Copy)]
struct Glass {
    rect: Rect,
    radius: f64,
    surface: Surface,
    opacity: f64,
    scale: f64,
    brightness: f64,
    glint: Option<GlintSample>,
}

fn draw_glass(
    pixmap: &mut Pixmap,
    tokens: &Tokens,
    theme: Theme,
    transform: Transform,
    back: Option<&Backdrop>,
    g: Glass,
) {
    if g.opacity <= 0.0 {
        return;
    }
    let Some(path) = lens_path(g.rect, g.radius, g.scale) else {
        return;
    };
    let gt = tokens.glass_theme(theme);
    let surface = g.surface.look(tokens);

    draw_shadow(
        pixmap,
        tokens,
        theme,
        transform,
        (g.rect, g.radius),
        (g.scale, surface.contact),
        g.opacity,
        back.is_none(),
    );
    // Fading, the glass hides what is under it ahead of what it holds.
    let g = Glass {
        opacity: crate::lens::body(g.opacity),
        ..g
    };

    // Over a backdrop: the lens reads it, bent and lit.
    if let Some(back) = back {
        draw_lens(pixmap, tokens, theme, transform, back, &g, surface);
        if let Some(s) = g.glint {
            draw_glint(pixmap, tokens, theme, transform, &path, &g, s);
        }
        return;
    }

    // Tint, dimmed by brightness.
    let b = g.brightness.clamp(0.0, 1.0);
    let tint = TokenColor {
        r: (f64::from(gt.tint.r) * b).round() as u8,
        g: (f64::from(gt.tint.g) * b).round() as u8,
        b: (f64::from(gt.tint.b) * b).round() as u8,
    };
    pixmap.fill_path(
        &path,
        &solid(tint, surface.alpha * g.opacity),
        FillRule::Winding,
        transform,
        None,
    );

    // Inner sky light from the top.
    let (cx, _) = g.rect.center();
    let top = (g.rect.y + g.rect.h / 2.0 - g.rect.h * g.scale / 2.0) as f32;
    let mut glow = Paint::default();
    if let Some(shader) = RadialGradient::new(
        Point::from_xy(cx as f32, top),
        0.0,
        Point::from_xy(cx as f32, top),
        (g.rect.w * g.scale * 0.6) as f32,
        vec![
            GradientStop::new(
                0.0,
                color(tokens.palette(theme).glow, gt.inner_glow * g.opacity * b),
            ),
            GradientStop::new(1.0, color(tokens.palette(theme).glow, 0.0)),
        ],
        SpreadMode::Pad,
        Transform::identity(),
    ) {
        glow.shader = shader;
        pixmap.fill_path(&path, &glow, FillRule::Winding, transform, None);
    }

    // Glint band, clipped to the panel.
    if let Some(s) = g.glint {
        draw_glint(pixmap, tokens, theme, transform, &path, &g, s);
    }

    // Rim hairline and specular top edge: edges come from light, not lines.
    let rim = Stroke {
        width: 1.0,
        ..Stroke::default()
    };
    let mut rim_paint = Paint::default();
    rim_paint.set_color(rim_light(
        tokens,
        theme,
        gt.rim * surface.edge * g.opacity * b,
    ));
    rim_paint.anti_alias = true;
    pixmap.stroke_path(&path, &rim_paint, &rim, transform, None);
    let w = g.rect.w * g.scale;
    let c = (g.radius * g.scale).min(w / 2.0);
    let left = (cx - w / 2.0 + c) as f32;
    let right = (cx + w / 2.0 - c) as f32;
    let mut pb = PathBuilder::new();
    pb.move_to(left, top + 0.5);
    pb.line_to(right, top + 0.5);
    if let Some(edge) = pb.finish() {
        let spec = linear(
            (left, top),
            (right, top),
            peaked(
                white(0.0),
                white(gt.specular * surface.edge * g.opacity * b),
            ),
        )
        .unwrap_or_default();
        pixmap.stroke_path(&edge, &spec, &rim, transform, None);
    }
}

/// What glass reads: what was drawn before the items, blurred, at a
/// quarter of the device size, in linear light.
pub struct Backdrop {
    w: usize,
    h: usize,
    px: Vec<[f32; 3]>,
    /// The pointer as a light on the glass over it, stage px.
    pub pointer: Option<crate::scene::Pointer>,
}

/// The backdrop's scale-down: what the GPU's blur chain's first levels do.
const BACK_STEP: usize = 4;

impl Backdrop {
    /// `pixmap` as it is now, blurred as much as a card's glass (the GPU blurs once,
    /// by the card's radius, for every lens).
    pub fn new(pixmap: &Pixmap, tokens: &Tokens, transform: Transform) -> Self {
        let (fw, fh) = (pixmap.width() as usize, pixmap.height() as usize);
        let (w, h) = (fw.div_ceil(BACK_STEP).max(1), fh.div_ceil(BACK_STEP).max(1));
        let lut = to_linear_lut();
        let data = pixmap.data();
        // Each sample is the mean of its block in linear light, summed row by row.
        let mut px = vec![[0.0f32; 3]; w * h];
        par_rows(&mut px, w, fw * fh * 3, |y, row| {
            let rows = y * BACK_STEP..((y + 1) * BACK_STEP).min(fh);
            for (x, out) in row.iter_mut().enumerate() {
                let (x0, x1) = (x * BACK_STEP, ((x + 1) * BACK_STEP).min(fw));
                let mut sum = [0.0f32; 3];
                for sy in rows.clone() {
                    for p in data[(sy * fw + x0) * 4..(sy * fw + x1) * 4]
                        .as_chunks::<4>()
                        .0
                    {
                        sum[0] += lut[usize::from(p[0])];
                        sum[1] += lut[usize::from(p[1])];
                        sum[2] += lut[usize::from(p[2])];
                    }
                }
                let n = ((rows.len() * (x1 - x0)) as f32).max(1.0);
                *out = [sum[0] / n, sum[1] / n, sum[2] / n];
            }
        });
        // Three box passes each way make a Gaussian; its sigma is half the radius.
        let device = f64::from(transform.sx.abs().max(1e-3));
        let sigma = tokens.glass.surface.card.blur * device / 2.0 / BACK_STEP as f64;
        let width = (4.0 * sigma * sigma + 1.0).sqrt();
        let r = ((width - 1.0) / 2.0).round().max(0.0) as usize;
        let mut back = Self {
            w,
            h,
            px,
            pointer: None,
        };
        for _ in 0..3 {
            back.box_pass(r, true);
            back.box_pass(r, false);
        }
        back
    }

    /// One box pass of radius `r`, held at the edges, as a running sum. Down the
    /// columns, it runs along the rows of the transposed samples.
    fn box_pass(&mut self, r: usize, across: bool) {
        if r == 0 {
            return;
        }
        if across {
            box_lines(&mut self.px, self.w, r);
        } else {
            let mut columns = transpose(&self.px, self.w, self.h);
            box_lines(&mut columns, self.h, r);
            self.px = transpose(&columns, self.h, self.w);
        }
    }

    /// The blurred backdrop at device point `(x, y)`, bilinear, held at its edges.
    fn sample(&self, x: f64, y: f64) -> [f32; 3] {
        let fx = (x / BACK_STEP as f64 - 0.5).clamp(0.0, (self.w - 1) as f64);
        let fy = (y / BACK_STEP as f64 - 0.5).clamp(0.0, (self.h - 1) as f64);
        let (x0, y0) = (fx.floor() as usize, fy.floor() as usize);
        let (x1, y1) = ((x0 + 1).min(self.w - 1), (y0 + 1).min(self.h - 1));
        let (tx, ty) = ((fx - x0 as f64) as f32, (fy - y0 as f64) as f32);
        let p = |x: usize, y: usize| self.px[y * self.w + x];
        let (a, b, c, d) = (p(x0, y0), p(x1, y0), p(x0, y1), p(x1, y1));
        std::array::from_fn(|i| {
            let top = a[i] + (b[i] - a[i]) * tx;
            let bottom = c[i] + (d[i] - c[i]) * tx;
            top + (bottom - top) * ty
        })
    }
}

/// A box of radius `r` along each line of `len` samples in `px`, held at the line's
/// ends, as a running sum.
fn box_lines(px: &mut [[f32; 3]], len: usize, r: usize) {
    let n = (2 * r + 1) as f32;
    let last = len - 1;
    let work = px.len() * 3;
    par_rows(px, len, work, |_, out| {
        let line = out.to_vec();
        let mut sum = [0.0f32; 3];
        for j in 0..=2 * r {
            let v = line[j.saturating_sub(r).min(last)];
            for c in 0..3 {
                sum[c] += v[c];
            }
        }
        for (i, o) in out.iter_mut().enumerate() {
            *o = [sum[0] / n, sum[1] / n, sum[2] / n];
            let (add, drop) = (line[(i + r + 1).min(last)], line[i.saturating_sub(r)]);
            for c in 0..3 {
                sum[c] += add[c] - drop[c];
            }
        }
    });
}

/// The least work a thread takes in [`par_bands`], in elements (a pixel's channels,
/// a sample): below this, starting a thread costs more than it saves.
const WORK: usize = 16_384;

/// Calls `row(i, line)` for each `stride`-long line `i` of `data`, the lines split
/// into bands across threads as `work` keeps them busy ([`par_bands`]).
fn par_rows<T: Send>(
    data: &mut [T],
    stride: usize,
    work: usize,
    row: impl Fn(usize, &mut [T]) + Sync,
) {
    par_bands(data, stride, work, |at, band| {
        for (i, line) in band.chunks_exact_mut(stride).enumerate() {
            row(at + i, line);
        }
    });
}

/// Splits `data`, lines `stride` long, into bands of whole lines, one a thread for
/// as many of the machine's threads as `work` (elements computed) keeps busy, and
/// calls `band(first_line, lines)` for each, at once. Each line is read and written
/// by its own band alone, so the pixels are the same however the work is split.
fn par_bands<T: Send>(
    data: &mut [T],
    stride: usize,
    work: usize,
    band: impl Fn(usize, &mut [T]) + Sync,
) {
    let stride = stride.max(1);
    let lines = data.len() / stride;
    let threads = std::thread::available_parallelism()
        .map_or(1, std::num::NonZero::get)
        .min(lines)
        .min(work / WORK);
    if threads <= 1 {
        band(0, data);
        return;
    }
    let size = lines.div_ceil(threads);
    let band = &band;
    std::thread::scope(|scope| {
        for (b, chunk) in data.chunks_mut(size * stride).enumerate() {
            scope.spawn(move || band(b * size, chunk));
        }
    });
}

/// `px`, `w` wide and `h` high, turned so its columns are rows.
fn transpose(px: &[[f32; 3]], w: usize, h: usize) -> Vec<[f32; 3]> {
    let mut out = vec![[0.0f32; 3]; px.len()];
    for (y, row) in px.chunks_exact(w).enumerate() {
        for (x, v) in row.iter().enumerate() {
            out[x * h + y] = *v;
        }
    }
    out
}

fn to_linear_lut() -> &'static [f32; 256] {
    static LUT: std::sync::OnceLock<[f32; 256]> = std::sync::OnceLock::new();
    LUT.get_or_init(|| std::array::from_fn(|i| glint_core::srgb::decode(i as f64 / 255.0) as f32))
}

/// Steps in [`to_srgb_lut`]: fine enough that a step near black is under half a level.
const SRGB_STEPS: usize = 8192;

/// Linear light to sRGB bytes, `SRGB_STEPS` entries from 0 to 1.
fn to_srgb_lut() -> &'static [u8] {
    const STEPS: usize = SRGB_STEPS;
    static LUT: std::sync::OnceLock<Vec<u8>> = std::sync::OnceLock::new();
    LUT.get_or_init(|| {
        (0..STEPS)
            .map(|i| {
                let v = i as f64 / (STEPS - 1) as f64;
                (glint_core::srgb::encode(v) * 255.0)
                    .round()
                    .clamp(0.0, 255.0) as u8
            })
            .collect()
    })
}

fn to_srgb_u8(lut: &[u8], v: f32) -> u8 {
    lut[(v.clamp(0.0, 1.0) * (SRGB_STEPS - 1) as f32 + 0.5) as usize]
}

/// A picture's light round it (`glass.wgsl` kind 10 does the same): its
/// corners' colors mixed across it in linear light, falling off as a square past its
/// edge over its reach, at the theme's strength. `shape` is its corner radius and
/// its reach.
#[expect(
    clippy::too_many_arguments,
    reason = "one bloom's fields and the target"
)]
fn draw_bloom(
    pixmap: &mut Pixmap,
    tokens: &Tokens,
    theme: Theme,
    transform: Transform,
    rect: Rect,
    (radius, reach): (f64, f64),
    colors: &[[f64; 3]; 4],
    opacity: f64,
) {
    let strength = (tokens.glass_theme(theme).bloom * opacity) as f32;
    let s = f64::from(transform.sx.abs().max(1e-3));
    let half = (rect.w * s / 2.0, rect.h * s / 2.0);
    if strength <= 0.0 || half.0 <= 0.0 || half.1 <= 0.0 {
        return;
    }
    let (cx, cy) = rect.center();
    let (dcx, dcy) = (
        cx * f64::from(transform.sx) + f64::from(transform.tx),
        cy * f64::from(transform.sy) + f64::from(transform.ty),
    );
    let reach = (reach * s).max(1.0);
    let r = radius * s;
    let corner: [[f32; 3]; 4] =
        colors.map(|c| c.map(|v| glint_core::srgb::decode(v.clamp(0.0, 1.0)) as f32));
    let (pw, ph) = (pixmap.width() as i64, pixmap.height() as i64);
    let x0 = ((dcx - half.0 - reach - 1.0).floor() as i64).clamp(0, pw);
    let x1 = ((dcx + half.0 + reach + 1.0).ceil() as i64).clamp(0, pw);
    let y0 = ((dcy - half.1 - reach - 1.0).floor() as i64).clamp(0, ph);
    let y1 = ((dcy + half.1 + reach + 1.0).ceil() as i64).clamp(0, ph);
    each_pixel(pixmap, (x0, x1), (y0, y1), |(fx, fy), px| {
        let v = ((fy - dcy + half.1) / (2.0 * half.1)).clamp(0.0, 1.0) as f32;
        let d = (-crate::lens::edge((fx - dcx, fy - dcy), half, r).inset).max(0.0);
        let k = (1.0 - d / reach).max(0.0) as f32;
        let a = k * k * strength;
        if a <= 0.0 {
            return;
        }
        let u = ((fx - dcx + half.0) / (2.0 * half.0)).clamp(0.0, 1.0) as f32;
        let c = std::array::from_fn(|ch| {
            let top = corner[0][ch] + (corner[1][ch] - corner[0][ch]) * u;
            let bottom = corner[2][ch] + (corner[3][ch] - corner[2][ch]) * u;
            top + (bottom - top) * v
        });
        blend(px, c, a);
    });
}

fn linear_of(c: TokenColor) -> [f32; 3] {
    let lut = to_linear_lut();
    [
        lut[usize::from(c.r)],
        lut[usize::from(c.g)],
        lut[usize::from(c.b)],
    ]
}

/// A lens over the backdrop (`glass.wgsl` kind 1 does the same): read bent along its
/// edge with a faint prism, made more vivid, tinted, lit from inside at the top, a
/// hairline all round and the curved edge catching the light.
fn draw_lens(
    pixmap: &mut Pixmap,
    tokens: &Tokens,
    theme: Theme,
    transform: Transform,
    back: &Backdrop,
    g: &Glass,
    surface: glint_core::tokens::GlassSurface,
) {
    use crate::lens;
    let k = &tokens.glass;
    let gt = tokens.glass_theme(theme);
    let p = tokens.palette(theme);
    let s = f64::from(transform.sx.abs().max(1e-3));
    let (cx, cy) = g.rect.center();
    let (dcx, dcy) = (
        cx * f64::from(transform.sx) + f64::from(transform.tx),
        cy * f64::from(transform.sy) + f64::from(transform.ty),
    );
    let half = (g.rect.w * g.scale * s / 2.0, g.rect.h * g.scale * s / 2.0);
    if half.0 <= 0.0 || half.1 <= 0.0 {
        return;
    }
    let radius = g.radius * g.scale * s;
    let (bezel, refraction) = lens::fit(half, k.bezel * s, k.refraction * s);
    let light = (k.light_dir[0], k.light_dir[1]);
    let tint = linear_of(gt.tint);
    let glow = linear_of(p.glow);
    let glow_k = gt.inner_glow as f32;
    let rim_color: [f32; 3] = std::array::from_fn(|i| 1.0 + (glow[i] - 1.0) * gt.rim_light as f32);
    // The pointer's light, in device px.
    let kp = &k.pointer;
    let hand = back.pointer.filter(|h| h.strength > 0.0).map(|h| {
        (
            h.x * f64::from(transform.sx) + f64::from(transform.tx),
            h.y * f64::from(transform.sy) + f64::from(transform.ty),
            h.strength as f32,
        )
    });
    // White light turned toward glacier.
    let lit = linear_of(tokens.palette(theme).glacier);
    let hand_color: [f32; 3] =
        std::array::from_fn(|i| 1.0 + (lit[i] - 1.0) * gt.pointer_tint as f32);
    let (pw, ph) = (pixmap.width() as i64, pixmap.height() as i64);
    let x0 = ((dcx - half.0 - 1.0).floor() as i64).clamp(0, pw);
    let x1 = ((dcx + half.0 + 1.0).ceil() as i64).clamp(0, pw);
    let y0 = ((dcy - half.1 - 1.0).floor() as i64).clamp(0, ph);
    let y1 = ((dcy + half.1 + 1.0).ceil() as i64).clamp(0, ph);
    let disp = k.dispersion;
    let (saturate, behind) = (k.saturate as f32, gt.behind as f32);
    let brightness = g.brightness as f32;
    let (a, edge) = (surface.alpha as f32, surface.edge as f32);
    // Past this far in, nothing bends or catches light: the lens's flat middle.
    let edge_zone = bezel.max(k.highlight_width * s).max(2.25 * s);
    each_pixel(pixmap, (x0, x1), (y0, y1), |(fx, fy), px| {
        let top = ((fy - dcy + half.1) / half.1.max(1.0)).clamp(0.0, 1.0) as f32;
        let inner = glow.map(|v| v * glow_k * (1.0 - top));
        let e = lens::edge((fx - dcx, fy - dcy), half, radius);
        let d = -e.inset;
        let coverage = (0.5 - d).clamp(0.0, 1.0);
        if coverage <= 0.0 {
            return;
        }
        let (seen, edge_light) = if e.inset >= edge_zone {
            (back.sample(fx, fy), [0.0; 3])
        } else {
            let (ox, oy) = lens::offset(e, bezel, refraction);
            let red = back.sample(fx + ox * (1.0 + disp), fy + oy * (1.0 + disp))[0];
            let green = back.sample(fx + ox, fy + oy)[1];
            let blue = back.sample(fx + ox * (1.0 - disp), fy + oy * (1.0 - disp))[2];
            let rim = 1.0 - smoothstep(0.0, 1.5 * s, (d + 0.75 * s).abs()) as f32;
            let lit = (lens::highlight(e, light, k.highlight_width * s, gt.specular, gt.reflection)
                * coverage) as f32
                * edge;
            let sheen = lens::sheen(e, bezel, light, gt.sheen) as f32;
            let tone = gt.rim as f32 * edge * rim + sheen;
            (
                [red, green, blue],
                [
                    rim_color[0] * tone + lit,
                    rim_color[1] * tone + lit,
                    rim_color[2] * tone + lit,
                ],
            )
        };
        let hand_light = hand.map_or(0.0, |(hx, hy, strength)| {
            let (line, glow) = lens::pointer(
                e,
                (hx - fx, hy - fy),
                kp.radius * s,
                kp.width * s,
                gt.pointer,
                gt.pointer_glow,
            );
            ((line * coverage + glow) as f32 * strength).min(1.0)
        });
        let lum = 0.2126 * seen[0] + 0.7152 * seen[1] + 0.0722 * seen[2];
        let held = crate::blend::held_back(lum, behind);
        let cover = (coverage * g.opacity) as f32;
        let v = std::array::from_fn(|ch| {
            let vivid = (lum + (seen[ch] - lum) * saturate) * held;
            let lit = vivid + (tint[ch] - vivid) * a + inner[ch] + edge_light[ch];
            (lit + (hand_color[ch] - lit) * hand_light) * brightness
        });
        blend(px, v, cover);
    });
}

fn smoothstep(e0: f64, e1: f64, x: f64) -> f64 {
    let t = ((x - e0) / (e1 - e0)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

fn draw_glint(
    pixmap: &mut Pixmap,
    tokens: &Tokens,
    theme: Theme,
    transform: Transform,
    path: &Path,
    g: &Glass,
    s: GlintSample,
) {
    if s.intensity <= 0.0 {
        return;
    }
    let (cx, cy) = g.rect.center();
    let (w, h) = (g.rect.w * g.scale, g.rect.h * g.scale);
    let (x0, y0) = (cx - w / 2.0, cy - h / 2.0);
    let diagonal = (w * w + h * h).sqrt();
    // Band center slides along the diagonal; the band is tilted from vertical.
    let (px, py) = (x0 + s.position * w, y0 + s.position * h);
    let theta = s.angle_deg.to_radians();
    let (nx, ny) = (theta.cos(), theta.sin());
    let half = (s.width * diagonal / 2.0).max(0.5);
    // White light turned toward glacier.
    let lit = tokens.palette(theme).glacier;
    let mix = |c: u8| (255.0 + (f64::from(c) - 255.0) * s.tint).round() as u8;
    let light = TokenColor {
        r: mix(lit.r),
        g: mix(lit.g),
        b: mix(lit.b),
    };
    let peak = s.intensity * g.opacity;
    if let Some(paint) = linear(
        ((px - nx * half) as f32, (py - ny * half) as f32),
        ((px + nx * half) as f32, (py + ny * half) as f32),
        peaked(color(light, 0.0), color(light, peak)),
    ) {
        pixmap.fill_path(path, &paint, FillRule::Winding, transform, None);
    }
}

#[derive(Clone, Copy)]
struct Ring {
    cx: f64,
    cy: f64,
    radius: f64,
    width: f64,
    opacity: f64,
    glint_turn: f64,
    glint_intensity: f64,
    glint_tail: f64,
}

/// The buffer ring as lit glass: a soft shade along it so it reads on a
/// bright frame, a clear track, light along its outer edge from overhead and along
/// its inner edge from below (a tube catching the light), and the glint: a bright
/// head with a tail of light behind it.
fn draw_ring(pixmap: &mut Pixmap, tokens: &Tokens, theme: Theme, transform: Transform, r: Ring) {
    if r.opacity <= 0.0 {
        return;
    }
    let o = &tokens.overlay;
    let gt = tokens.glass_theme(theme);
    let (cx, cy) = (r.cx as f32, r.cy as f32);
    let circle = |radius: f64| PathBuilder::from_circle(cx, cy, radius.max(0.1) as f32);
    let stroke = |width: f64| Stroke {
        width: width as f32,
        ..Stroke::default()
    };
    // A faint shade along it, and the glass: its navy body, then its clear track.
    if let Some(path) = circle(r.radius) {
        pixmap.stroke_path(
            &path,
            &solid(gt.shadow_color, o.shadow * o.shade * r.opacity),
            &stroke(r.width + o.beam_glow),
            transform,
            None,
        );
        pixmap.stroke_path(
            &path,
            &solid(gt.tint, o.body * r.opacity),
            &stroke(r.width),
            transform,
            None,
        );
        pixmap.stroke_path(
            &path,
            &solid(white_ink(), o.track * r.opacity),
            &stroke(r.width),
            transform,
            None,
        );
    }
    // Its edges of light: the outer brightest at the top, the inner at the foot.
    let top = (r.cy - r.radius) as f32;
    let foot = (r.cy + r.radius) as f32;
    for (radius, high, low) in [
        (
            r.radius + r.width / 2.0 - 0.5,
            o.ring_edge,
            o.ring_edge * o.edge_low,
        ),
        (
            r.radius - r.width / 2.0 + 0.5,
            o.ring_edge * o.edge_low,
            o.ring_edge / 2.0,
        ),
    ] {
        if let Some(path) = circle(radius) {
            let paint = linear(
                (cx, top),
                (cx, foot),
                vec![
                    GradientStop::new(0.0, white(high * r.opacity)),
                    GradientStop::new(1.0, white(low * r.opacity)),
                ],
            )
            .unwrap_or_default();
            pixmap.stroke_path(&path, &paint, &stroke(1.0), transform, None);
        }
    }
    if r.glint_intensity > 0.0 {
        draw_ring_glint(pixmap, tokens, theme, transform, &r);
    }
}

/// The glint on the ring: its tail, in short arcs fading from the head, then the
/// head, a white core in the accent's soft light. Light adds.
fn draw_ring_glint(
    pixmap: &mut Pixmap,
    tokens: &Tokens,
    theme: Theme,
    transform: Transform,
    r: &Ring,
) {
    const STEPS: usize = 18;
    let light = tone_color(tokens, theme, Tone::Accent);
    let k = (r.glint_intensity * r.opacity).min(1.0);
    let tail = r.glint_tail;
    let o = &tokens.overlay;
    for i in 0..STEPS {
        let (f0, f1) = (i as f64 / STEPS as f64, (i + 1) as f64 / STEPS as f64);
        let (a, b) = (r.glint_turn + tail * f0, r.glint_turn + tail * f1);
        let Some(path) = arc_path(r.cx, r.cy, r.radius, a.min(b), (b - a).abs()) else {
            continue;
        };
        let f = (f0 + f1) / 2.0;
        let fade = (1.0 - f) * (1.0 - f);
        let mut paint = solid(
            mix_white(light, o.tail_white - o.tail_white_fall * f),
            k * fade,
        );
        paint.blend_mode = tiny_skia::BlendMode::Plus;
        let line = Stroke {
            width: (r.width * (1.0 - o.tail_taper * f)) as f32,
            ..Stroke::default()
        };
        pixmap.stroke_path(&path, &paint, &line, transform, None);
    }
    let angle = r.glint_turn * std::f64::consts::TAU - std::f64::consts::FRAC_PI_2;
    let (hx, hy) = (r.cx + r.radius * angle.cos(), r.cy + r.radius * angle.sin());
    spark(
        pixmap,
        transform,
        (hx, hy),
        r.width * tokens.overlay.head,
        light,
        k,
        &tokens.overlay,
    );
}

/// What the raster needs of a rim.
#[derive(Clone, Copy)]
struct Rim {
    rect: Rect,
    radius: f64,
    turn: f64,
    strength: f64,
    comet: f64,
    comet_intensity: f64,
    opacity: f64,
}

/// The Island's rim: its outline walked in short segments, each stroked in the
/// lights' mix at its middle, the comet over them, and the soft outer light as a few
/// widening faint strokes (the GPU draws it smooth).
fn draw_rim(pixmap: &mut Pixmap, tokens: &Tokens, theme: Theme, transform: Transform, r: Rim) {
    use crate::rim::{Outline, comet, lights};
    const GLOW_STEPS: u32 = 3;
    if r.opacity <= 0.0 {
        return;
    }
    let k = &tokens.island;
    let lit = tokens.island_theme(theme);
    let outline = Outline::new(r.rect.w, r.rect.h, r.radius);
    let (cx, cy) = r.rect.center();
    // About 4 px a segment, enough for a smooth curve and an even mix.
    let n = (outline.length() / 4.0).ceil().clamp(16.0, 1024.0) as usize;
    let at = |i: usize| i as f64 / n as f64;
    let mix = |a: TokenColor, b: TokenColor, wa: f64, wb: f64| {
        let total = (wa + wb).max(1e-9);
        let c = |x: u8, y: u8| ((f64::from(x) * wa + f64::from(y) * wb) / total).round() as u8;
        TokenColor {
            r: c(a.r, b.r),
            g: c(a.g, b.g),
            b: c(a.b, b.b),
        }
    };
    let segment = |i: usize| -> Option<Path> {
        let (x0, y0) = outline.point(at(i));
        let (x1, y1) = outline.point(at(i + 1));
        let mut pb = PathBuilder::new();
        pb.move_to((cx + x0) as f32, (cy + y0) as f32);
        pb.line_to((cx + x1) as f32, (cy + y1) as f32);
        pb.finish()
    };
    let stroke = |width: f64| Stroke {
        width: width as f32,
        line_cap: tiny_skia::LineCap::Butt,
        ..Stroke::default()
    };
    for i in 0..n {
        let mid = at(i) + 0.5 / n as f64;
        let (warm, cool) = lights(mid, r.turn);
        let shade = mix(lit.warm, lit.cool, warm, cool);
        let Some(path) = segment(i) else { continue };
        // The outer light: stepped strokes, centered on the rim, half of each outside.
        for step in 1..=GLOW_STEPS {
            let f = f64::from(step) / f64::from(GLOW_STEPS);
            // The outer light rises and falls with the rim's own, never
            // past its own brightest (a comet's swell lights only the line).
            let rise = (r.strength / k.strength.max(1e-6)).min(1.0);
            let alpha = k.glow_strength * rise * (warm + cool) * r.opacity / f64::from(GLOW_STEPS);
            pixmap.stroke_path(
                &path,
                &solid(lit.warm, alpha * (1.0 - f * 0.5)),
                &stroke(2.0 * k.glow * f),
                transform,
                None,
            );
        }
        let alpha = r.strength * (warm + cool) * r.opacity;
        pixmap.stroke_path(&path, &solid(shade, alpha), &stroke(k.rim), transform, None);
        let c = comet(mid, r.comet, k.tail) * r.comet_intensity;
        if c > 0.0 {
            let head = mix(
                TokenColor {
                    r: 255,
                    g: 255,
                    b: 255,
                },
                lit.warm,
                1.0 - lit.comet_tint,
                lit.comet_tint,
            );
            pixmap.stroke_path(
                &path,
                &solid(head, (c * r.opacity).min(1.0)),
                &stroke(k.rim * 1.6),
                transform,
                None,
            );
        }
    }
}

/// A circular arc from `start_turn` for `sweep_turn` turns, clockwise from 12 o'clock.
pub fn arc_path(cx: f64, cy: f64, radius: f64, start_turn: f64, sweep_turn: f64) -> Option<Path> {
    if radius <= 0.0 || sweep_turn <= 0.0 {
        return None;
    }
    let (cx, cy, r) = (cx as f32, cy as f32, radius as f32);
    let start = start_turn as f32 * TAU - FRAC_PI_2;
    let sweep = (sweep_turn as f32).min(1.0) * TAU;
    let segments = (sweep / FRAC_PI_2).ceil().max(1.0) as u32;
    let step = sweep / segments as f32;
    // Cubic Bezier approximation of each segment of at most a quarter turn.
    let k = 4.0 / 3.0 * (step / 4.0).tan();
    let mut pb = PathBuilder::new();
    let point = |a: f32| (cx + r * a.cos(), cy + r * a.sin());
    let (x, y) = point(start);
    pb.move_to(x, y);
    for i in 0..segments {
        let a0 = start + step * i as f32;
        let a1 = a0 + step;
        let (x0, y0) = point(a0);
        let (x1, y1) = point(a1);
        pb.cubic_to(
            x0 - k * r * a0.sin(),
            y0 + k * r * a0.cos(),
            x1 + k * r * a1.sin(),
            y1 - k * r * a1.cos(),
            x1,
            y1,
        );
    }
    pb.finish()
}

#[expect(
    clippy::too_many_arguments,
    reason = "one call site; a struct adds nothing here"
)]
fn draw_thumb(
    pixmap: &mut Pixmap,
    tokens: &Tokens,
    theme: Theme,
    transform: Transform,
    rect: Rect,
    radius: f64,
    blur: f64,
    opacity: f64,
    scale: f64,
) {
    if opacity <= 0.0 || rect.w <= 0.0 || rect.h <= 0.0 {
        return;
    }
    let Some(clip) = lens_path(rect, radius, scale) else {
        return;
    };
    // Render the frame at device resolution so blur is measured in device pixels.
    let device = transform.sx.abs().max(1e-3) as f64;
    let (w, h) = (rect.w * scale, rect.h * scale);
    let (pw, ph) = (
        (w * device).ceil().max(1.0) as u32,
        (h * device).ceil().max(1.0) as u32,
    );
    let Some(mut frame) = Pixmap::new(pw, ph) else {
        return;
    };
    paint_fake_frame(&mut frame, tokens, theme);
    box_blur(&mut frame, (blur * scale * device).round() as usize);

    let Some(mut mask) = Mask::new(pixmap.width(), pixmap.height()) else {
        return;
    };
    mask.fill_path(&clip, FillRule::Winding, true, transform);
    let (cx, cy) = rect.center();
    let mut origin = Point::from_xy((cx - w / 2.0) as f32, (cy - h / 2.0) as f32);
    transform.map_point(&mut origin);
    let (dx, dy) = (origin.x, origin.y);
    let paint = PixmapPaint {
        opacity: opacity.clamp(0.0, 1.0) as f32,
        ..PixmapPaint::default()
    };
    pixmap.draw_pixmap(
        0,
        0,
        frame.as_ref(),
        &paint,
        Transform::from_translate(dx, dy),
        Some(&mask),
    );
}

/// A stand-in for a captured game frame, drawn from palette tokens: a dusk sky, a
/// sun and a horizon. Content, not chrome.
fn paint_fake_frame(frame: &mut Pixmap, tokens: &Tokens, theme: Theme) {
    let p = tokens.palette(theme);
    let accent = tokens.accent(theme);
    let (w, h) = (frame.width() as f32, frame.height() as f32);
    let paint = linear(
        (0.0, 0.0),
        (0.0, h),
        vec![
            GradientStop::new(0.0, color(p.sky[0], 1.0)),
            GradientStop::new(0.6, color(p.glow, 1.0)),
            GradientStop::new(1.0, color(accent, 1.0)),
        ],
    )
    .unwrap_or_default();
    frame.fill(Color::BLACK);
    if let Some(r) = tiny_skia::Rect::from_xywh(0.0, 0.0, w, h) {
        frame.fill_rect(r, &paint, Transform::identity(), None);
    }
    if let Some(sun) = PathBuilder::from_circle(w * 0.7, h * 0.55, h * 0.16) {
        frame.fill_path(
            &sun,
            &solid(p.text_primary, 0.9),
            FillRule::Winding,
            Transform::identity(),
            None,
        );
    }
    let mut pb = PathBuilder::new();
    pb.move_to(0.0, h * 0.72);
    pb.line_to(w * 0.3, h * 0.62);
    pb.line_to(w * 0.55, h * 0.74);
    pb.line_to(w * 0.8, h * 0.66);
    pb.line_to(w, h * 0.7);
    pb.line_to(w, h);
    pb.line_to(0.0, h);
    pb.close();
    if let Some(hills) = pb.finish() {
        frame.fill_path(
            &hills,
            &solid(p.bg, 1.0),
            FillRule::Winding,
            Transform::identity(),
            None,
        );
    }
}

/// The overlay's light: what a clear window draws over a game.
fn draw_light(
    pixmap: &mut Pixmap,
    tokens: &Tokens,
    theme: Theme,
    transform: Transform,
    light: &Light,
    opacity: f64,
) {
    if opacity <= 0.0 {
        return;
    }
    let o = &tokens.overlay;
    match *light {
        Light::Lens {
            rect,
            radius,
            scale,
            body,
            edge,
            glow,
            fill,
            brightness,
            tone,
            glint,
        } => {
            let rect = snapped(transform, rect, scale);
            let lens = LensLight {
                rect,
                radius: (radius * scale).min(rect.w / 2.0).min(rect.h / 2.0),
                body,
                edge,
                glow,
                fill,
                brightness: brightness.max(0.0),
                tone,
                opacity,
            };
            draw_lens_light(pixmap, tokens, theme, transform, &lens);
            if let Some(s) = glint {
                draw_lens_glint(pixmap, tokens, theme, transform, &lens, s);
            }
        }
        quiet @ (Light::Plate { .. }
        | Light::Scrim { .. }
        | Light::Mark { .. }
        | Light::Streak { .. }
        | Light::Star { .. }) => {
            draw_quiet(pixmap, tokens, theme, transform, quiet, opacity);
        }
        Light::Spark {
            cx,
            cy,
            radius,
            tone,
        } => spark(
            pixmap,
            transform,
            (cx, cy),
            radius,
            tone_color(tokens, theme, tone),
            opacity,
            o,
        ),
    }
}

/// The overlay's quiet material: a plate, a scrim under a picture's foot,
/// or a flat mark.
fn draw_quiet(
    pixmap: &mut Pixmap,
    tokens: &Tokens,
    theme: Theme,
    transform: Transform,
    light: Light,
    opacity: f64,
) {
    let o = &tokens.overlay;
    match light {
        Light::Streak { .. } => draw_streak(pixmap, tokens, theme, transform, &light, opacity),
        Light::Star { .. } => draw_star(pixmap, tokens, theme, transform, &light, opacity),
        Light::Plate {
            rect,
            radius,
            scale,
            body,
            edge,
            toned,
            brightness,
            tone,
            glint,
        } => {
            let rect = snapped(transform, rect, scale);
            let radius = (radius * scale).min(rect.w / 2.0).min(rect.h / 2.0);
            let plate = (body, edge, toned, brightness.max(0.0), tone);
            draw_plate(
                pixmap,
                tokens,
                theme,
                transform,
                (rect, radius),
                plate,
                opacity,
            );
            if let Some(s) = glint {
                draw_top_glint(pixmap, tokens, theme, transform, (rect, radius), s, opacity);
            }
        }
        Light::Scrim {
            rect,
            radius,
            reach,
        } => {
            let Some(path) = rounded_path(rect, radius) else {
                return;
            };
            let night = tokens.glass_theme(theme).tint;
            let foot = (rect.y + rect.h) as f32;
            let paint = linear(
                (0.0, foot - reach.min(rect.h) as f32),
                (0.0, foot),
                vec![
                    GradientStop::new(0.0, color(night, 0.0)),
                    GradientStop::new(1.0, color(night, o.scrim * opacity)),
                ],
            )
            .unwrap_or_default();
            pixmap.fill_path(&path, &paint, FillRule::Winding, transform, None);
        }
        Light::Mark {
            cx,
            cy,
            radius,
            width,
            start_turn,
            sweep_turn,
            tone,
        } => {
            let paint = solid(tone_color(tokens, theme, tone), opacity);
            if radius <= 0.0 {
                let mut pb = PathBuilder::new();
                pb.push_circle(cx as f32, cy as f32, (width / 2.0) as f32);
                if let Some(dot) = pb.finish() {
                    pixmap.fill_path(&dot, &paint, FillRule::Winding, transform, None);
                }
            } else if let Some(path) = arc_path(cx, cy, radius, start_turn, sweep_turn) {
                let stroke = Stroke {
                    width: width as f32,
                    ..Stroke::default()
                };
                pixmap.stroke_path(&path, &paint, &stroke, transform, None);
            }
        }
        // Drawn by `draw_light` itself.
        Light::Lens { .. } | Light::Spark { .. } => {}
    }
}

/// The point `t` along a cubic Bézier.
fn cubic(path: [(f64, f64); 4], t: f64) -> (f64, f64) {
    let u = 1.0 - t;
    let (a, b, c, d) = (u * u * u, 3.0 * u * u * t, 3.0 * u * t * t, t * t * t);
    (
        a * path[0].0 + b * path[1].0 + c * path[2].0 + d * path[3].0,
        a * path[0].1 + b * path[1].1 + c * path[2].1 + d * path[3].1,
    )
}

/// A ribbon along `path` from `span.0` to `span.1`, its width growing from nothing
/// at the tail to `width` at the head, round at the head.
fn ribbon(path: [(f64, f64); 4], span: (f64, f64), width: f64) -> Option<Path> {
    const STEPS: usize = 24;
    let (tail, head) = span;
    let at = |i: usize| tail + (head - tail) * i as f64 / STEPS as f64;
    let mut left = Vec::with_capacity(STEPS + 1);
    let mut right = Vec::with_capacity(STEPS + 1);
    for i in 0..=STEPS {
        let t = at(i);
        let (p, q) = (
            cubic(path, (t - 1e-3).max(0.0)),
            cubic(path, (t + 1e-3).min(1.0)),
        );
        let (dx, dy) = (q.0 - p.0, q.1 - p.1);
        let len = dx.hypot(dy).max(1e-9);
        let (nx, ny) = (-dy / len, dx / len);
        let u = i as f64 / STEPS as f64;
        let half = width * u.powf(0.8) / 2.0;
        let c = cubic(path, t);
        left.push((c.0 + nx * half, c.1 + ny * half));
        right.push((c.0 - nx * half, c.1 - ny * half));
    }
    let mut pb = PathBuilder::new();
    pb.move_to(left[0].0 as f32, left[0].1 as f32);
    for p in left.iter().skip(1).chain(right.iter().rev()) {
        pb.line_to(p.0 as f32, p.1 as f32);
    }
    pb.close();
    let tip = cubic(path, head);
    pb.push_circle(tip.0 as f32, tip.1 as f32, (width / 2.0) as f32);
    pb.finish()
}

/// A streak of light: a navy ribbon a little wider under it, then its
/// light, lavender at the tail, icy blue along it, mint at the head.
fn draw_streak(
    pixmap: &mut Pixmap,
    tokens: &Tokens,
    theme: Theme,
    transform: Transform,
    streak: &Light,
    opacity: f64,
) {
    let Light::Streak {
        path,
        span,
        width,
        under,
    } = *streak
    else {
        return;
    };
    if span.1 <= span.0 || opacity <= 0.0 {
        return;
    }
    let palette = tokens.palette(theme);
    let (tail, head) = (cubic(path, span.0), cubic(path, span.1));
    let ends = (
        (tail.0 as f32, tail.1 as f32),
        (head.0 as f32, head.1 as f32),
    );
    let night = tokens.glass_theme(theme).tint;
    if let (Some(shape), Some(paint)) = (
        ribbon(path, span, width + 2.0),
        linear(
            ends.0,
            ends.1,
            vec![
                GradientStop::new(0.0, color(night, 0.0)),
                GradientStop::new(1.0, color(night, under * opacity)),
            ],
        ),
    ) {
        pixmap.fill_path(&shape, &paint, FillRule::Winding, transform, None);
    }
    if let (Some(shape), Some(paint)) = (
        ribbon(path, span, width),
        linear(
            ends.0,
            ends.1,
            vec![
                GradientStop::new(0.0, color(palette.halo, 0.0)),
                GradientStop::new(0.5, color(palette.glacier, 0.6 * opacity)),
                GradientStop::new(1.0, color(tokens.accent(theme), opacity)),
            ],
        ),
    ) {
        pixmap.fill_path(&shape, &paint, FillRule::Winding, transform, None);
    }
}

/// A soft disc of `c` about `center`, `strength` at its middle and gone at `radius`.
fn soft_disc(
    pixmap: &mut Pixmap,
    transform: Transform,
    (center, radius): ((f64, f64), f64),
    c: TokenColor,
    strength: f64,
) {
    let (x, y, r) = (center.0 as f32, center.1 as f32, radius as f32);
    if strength <= 0.0 || r <= 0.0 {
        return;
    }
    let Some(circle) = PathBuilder::from_circle(x, y, r) else {
        return;
    };
    let mut paint = Paint::default();
    if let Some(shader) = RadialGradient::new(
        Point::from_xy(x, y),
        0.0,
        Point::from_xy(x, y),
        r,
        vec![
            GradientStop::new(0.0, color(c, strength)),
            GradientStop::new(1.0, color(c, 0.0)),
        ],
        SpreadMode::Pad,
        Transform::identity(),
    ) {
        paint.shader = shader;
    }
    paint.anti_alias = true;
    pixmap.fill_path(&circle, &paint, FillRule::Winding, transform, None);
}

/// Glint's star: the night's navy under it, a soft bloom of its light, and
/// the star itself, its middle a little toward white, icy at its tips (gold all over
/// when warm). No flash: nothing is pure white.
fn draw_star(
    pixmap: &mut Pixmap,
    tokens: &Tokens,
    theme: Theme,
    transform: Transform,
    star: &Light,
    opacity: f64,
) {
    let Light::Star {
        cx,
        cy,
        arms,
        bloom,
        under,
        tone,
    } = *star
    else {
        return;
    };
    let (center, light) = ((cx, cy), tone_color(tokens, theme, tone));
    let r = arms.0.max(arms.1);
    if opacity <= 0.0 || r <= 0.0 {
        return;
    }
    let night = tokens.glass_theme(theme).tint;
    soft_disc(pixmap, transform, (center, r * 1.5), night, under * opacity);
    soft_disc(pixmap, transform, (center, r * 2.4), light, bloom * opacity);
    let Some(star) = crate::identity::glint_path(center, arms) else {
        return;
    };
    let accent = light == tokens.accent(theme);
    let tips = if accent {
        tokens.palette(theme).glacier
    } else {
        light
    };
    let (x, y) = (center.0 as f32, center.1 as f32);
    let mut paint = Paint::default();
    if let Some(shader) = RadialGradient::new(
        Point::from_xy(x, y),
        0.0,
        Point::from_xy(x, y),
        r as f32,
        vec![
            GradientStop::new(0.0, color(mix_white(light, 0.35), opacity)),
            GradientStop::new(0.45, color(light, opacity)),
            GradientStop::new(1.0, color(tips, opacity)),
        ],
        SpreadMode::Pad,
        Transform::identity(),
    ) {
        paint.shader = shader;
    }
    paint.anti_alias = true;
    pixmap.fill_path(&star, &paint, FillRule::Winding, transform, None);
}

/// A quiet panel, its rect grown and snapped already: its flat navy body,
/// then its even white hairline, then its edge in its tone. Lifted (`brightness`
/// above 1), the body lightens with it and the hairline brightens.
fn draw_plate(
    pixmap: &mut Pixmap,
    tokens: &Tokens,
    theme: Theme,
    transform: Transform,
    (rect, radius): (Rect, f64),
    (body, edge, toned, brightness, tone): (f64, f64, f64, f64, Tone),
    opacity: f64,
) {
    let o = &tokens.overlay;
    if body > 0.0
        && let Some(path) = rounded_path(rect, radius)
    {
        let tint = scaled(tokens.glass_theme(theme).tint, brightness);
        let paint = solid(tint, o.plate * body * opacity);
        pixmap.fill_path(&path, &paint, FillRule::Winding, transform, None);
    }
    let Some(inset) = rounded_path(
        Rect::new(
            rect.x + 0.5,
            rect.y + 0.5,
            (rect.w - 1.0).max(0.0),
            (rect.h - 1.0).max(0.0),
        ),
        (radius - 0.5).max(0.0),
    ) else {
        return;
    };
    let hairline = Stroke {
        width: 1.0,
        ..Stroke::default()
    };
    let lift = brightness.max(1.0);
    if edge > 0.0 {
        let paint = solid(white_ink(), (o.plate_edge * edge * lift).min(1.0) * opacity);
        pixmap.stroke_path(&inset, &paint, &hairline, transform, None);
    }
    if toned > 0.0 {
        let paint = solid(
            tone_color(tokens, theme, tone),
            o.plate_tone * toned * opacity,
        );
        pixmap.stroke_path(&inset, &paint, &hairline, transform, None);
    }
}

/// A glint along a plate's top edge: a short light that runs from its
/// left corner to its right, brightest at its middle, white turned toward the accent
/// by the pass's tint. The pass's position runs it along; its width is its length, a
/// share of the edge.
fn draw_top_glint(
    pixmap: &mut Pixmap,
    tokens: &Tokens,
    theme: Theme,
    transform: Transform,
    (rect, radius): (Rect, f64),
    s: GlintSample,
    opacity: f64,
) {
    let a = s.intensity * opacity;
    if a <= 0.0 {
        return;
    }
    let (left, right) = (rect.x + radius, rect.x + rect.w - radius);
    let span = (right - left).max(1.0);
    let half = (s.width * span / 2.0).max(1.0);
    let at = left - half + s.position * (span + 2.0 * half);
    let light = mix_white(tokens.accent(theme), 1.0 - s.tint);
    let y = (rect.y + 0.5) as f32;
    let mut pb = PathBuilder::new();
    pb.move_to(left as f32, y);
    pb.line_to(right as f32, y);
    let Some(line) = pb.finish() else {
        return;
    };
    let paint = linear(
        ((at - half) as f32, y),
        ((at + half) as f32, y),
        peaked(color(light, 0.0), color(light, a.min(1.0))),
    )
    .unwrap_or_default();
    let stroke = Stroke {
        width: 1.5,
        ..Stroke::default()
    };
    pixmap.stroke_path(&line, &paint, &stroke, transform, None);
}

/// What the raster needs of a lens of light: its rect grown and snapped already.
struct LensLight {
    rect: Rect,
    radius: f64,
    body: f64,
    edge: f64,
    glow: f64,
    fill: f64,
    brightness: f64,
    tone: Tone,
    opacity: f64,
}

/// A lens of light, back to front: its halo and its deep
/// soft shadow round it, none under it (it is see-through); its navy body, clearer
/// at the top; the cool light inside its top; light filling it; its hairline of
/// light, brightest at the top; the specular top line.
#[expect(
    clippy::too_many_lines,
    reason = "a lens's layers, drawn in the order they stack"
)]
fn draw_lens_light(
    pixmap: &mut Pixmap,
    tokens: &Tokens,
    theme: Theme,
    transform: Transform,
    l: &LensLight,
) {
    let o = &tokens.overlay;
    let gt = tokens.glass_theme(theme);
    let Some(path) = rounded_path(l.rect, l.radius) else {
        return;
    };
    let light = tone_color(tokens, theme, l.tone);
    // Dimmed below 1; above 1 (under the pointer) its light rises, its body not.
    let dim = l.brightness.min(1.0);
    let lit = l.brightness;
    let (x0, y0) = (l.rect.x as f32, l.rect.y as f32);
    let (x1, y1) = ((l.rect.x + l.rect.w) as f32, (l.rect.y + l.rect.h) as f32);
    let (cx, _) = l.rect.center();
    if l.body > 0.0 {
        halo(
            pixmap,
            transform,
            (l.rect, l.radius),
            (o.shadow_drop, o.shadow_reach),
            gt.shadow_color,
            o.shadow * l.body * l.opacity,
        );
    }
    if l.glow > 0.0 {
        halo(
            pixmap,
            transform,
            (l.rect, l.radius),
            (0.0, o.glow),
            light,
            o.glow_strength * l.glow * l.opacity * dim,
        );
    }
    if l.body > 0.0 {
        // A lifted lens's body lightens with its light.
        let tint = scaled(gt.tint, l.brightness);
        let k = l.body * l.opacity;
        let paint = linear(
            (cx as f32, y0),
            (cx as f32, y1),
            vec![
                GradientStop::new(0.0, color(tint, o.body_top * k)),
                GradientStop::new(1.0, color(tint, o.body * k)),
            ],
        )
        .unwrap_or_default();
        pixmap.fill_path(&path, &paint, FillRule::Winding, transform, None);
        // The cool light inside its top.
        // An ellipse from the top's middle, most of the width across and most of the
        // height down, a soft inner glow.
        let [across, down] = o.inner_glow_size;
        let glow = tokens.palette(theme).glow;
        let mut inner = Paint::default();
        if let Some(shader) = RadialGradient::new(
            Point::from_xy(0.0, 0.0),
            0.0,
            Point::from_xy(0.0, 0.0),
            1.0,
            vec![
                GradientStop::new(0.0, color(glow, o.inner_glow * k * lit)),
                GradientStop::new(1.0, color(glow, 0.0)),
            ],
            SpreadMode::Pad,
            Transform::from_row(
                (l.rect.w * across).max(1.0) as f32,
                0.0,
                0.0,
                (l.rect.h * down).max(1.0) as f32,
                cx as f32,
                y0,
            ),
        ) {
            inner.shader = shader;
        }
        inner.anti_alias = true;
        pixmap.fill_path(&path, &inner, FillRule::Winding, transform, None);
    }
    if l.fill > 0.0 {
        // Light poured in from the top, fading toward the foot.
        let k = o.veil * l.fill * l.opacity * dim;
        let light = mix_white(light, o.fill_white);
        let mut paint = linear(
            (cx as f32, y0),
            (cx as f32, y1),
            vec![
                GradientStop::new(0.0, color(light, k)),
                GradientStop::new(1.0, color(light, k * o.edge_low)),
            ],
        )
        .unwrap_or_default();
        paint.blend_mode = tiny_skia::BlendMode::Plus;
        pixmap.fill_path(&path, &paint, FillRule::Winding, transform, None);
    }
    if l.edge <= 0.0 {
        return;
    }
    // The edges keep their light when the lens dims (a failed save's edge stays, an
    // ember), and lift with it.
    let k = l.edge * l.opacity * lit.max(1.0);
    let hairline = Stroke {
        width: 1.0,
        ..Stroke::default()
    };
    // A cool hairline is white light turned a little toward the accent, lit from
    // above. A warm one is the gold itself and glows all round, an ember: it reads
    // as a warning by light alone.
    let (edge_light, low) = match l.tone {
        Tone::Accent | Tone::Plain => (mix_white(light, o.edge_white), o.edge_low),
        Tone::Warm => (light, o.edge),
    };
    let rim = linear(
        (cx as f32, y0),
        (cx as f32, y1),
        vec![
            GradientStop::new(0.0, color(edge_light, o.edge * k)),
            GradientStop::new(1.0, color(edge_light, low * k)),
        ],
    )
    .unwrap_or_default();
    if let Some(inset) = rounded_path(
        Rect::new(
            l.rect.x + 0.5,
            l.rect.y + 0.5,
            (l.rect.w - 1.0).max(0.0),
            (l.rect.h - 1.0).max(0.0),
        ),
        (l.radius - 0.5).max(0.0),
    ) {
        pixmap.stroke_path(&inset, &rim, &hairline, transform, None);
    }
    // The specular top line, inset a hair: 1 px of white along the top.
    let c = l.radius as f32;
    let inset = o.specular_inset as f32;
    let (left, right) = (x0 + c * inset, x1 - c * inset);
    let mut pb = PathBuilder::new();
    pb.move_to(left, y0 + 1.0);
    pb.line_to(right, y0 + 1.0);
    if let Some(top) = pb.finish() {
        let spec = linear(
            (left, y0),
            (right, y0),
            peaked(white(0.0), white(o.specular * k)),
        )
        .unwrap_or_default();
        pixmap.stroke_path(&top, &spec, &hairline, transform, None);
    }
}

/// A glint pass across a lens of light: a soft diagonal band of white turned toward
/// its tone, added (a specular sweep), cut to the lens.
fn draw_lens_glint(
    pixmap: &mut Pixmap,
    tokens: &Tokens,
    theme: Theme,
    transform: Transform,
    l: &LensLight,
    s: GlintSample,
) {
    if s.intensity <= 0.0 {
        return;
    }
    let Some(path) = rounded_path(l.rect, l.radius) else {
        return;
    };
    let (w, h) = (l.rect.w, l.rect.h);
    let diagonal = (w * w + h * h).sqrt();
    let (px, py) = (l.rect.x + s.position * w, l.rect.y + s.position * h);
    let theta = s.angle_deg.to_radians();
    let (nx, ny) = (theta.cos(), theta.sin());
    let half = (s.width * diagonal / 2.0).max(0.5);
    let light = mix_white(tone_color(tokens, theme, l.tone), 1.0 - s.tint);
    let peak = s.intensity * l.opacity * l.brightness.min(1.0);
    let mut paint = linear(
        ((px - nx * half) as f32, (py - ny * half) as f32),
        ((px + nx * half) as f32, (py + ny * half) as f32),
        peaked(color(light, 0.0), color(light, peak)),
    )
    .unwrap_or_default();
    paint.blend_mode = tiny_skia::BlendMode::Plus;
    pixmap.fill_path(&path, &paint, FillRule::Winding, transform, None);
}

/// A point of light at `center`: a white core of `radius` in its color's soft light,
/// `beam_glow` px past the core. Light adds.
fn spark(
    pixmap: &mut Pixmap,
    transform: Transform,
    (cx, cy): (f64, f64),
    radius: f64,
    light: TokenColor,
    strength: f64,
    o: &OverlayLight,
) {
    if strength <= 0.0 || radius <= 0.0 {
        return;
    }
    let reach = o.beam_glow;
    let outer = (radius + reach) as f32;
    let core = (radius / (radius + reach)) as f32;
    let k = strength.min(1.0);
    let Some(circle) = PathBuilder::from_circle(cx as f32, cy as f32, outer) else {
        return;
    };
    let mut paint = Paint::default();
    if let Some(shader) = RadialGradient::new(
        Point::from_xy(cx as f32, cy as f32),
        0.0,
        Point::from_xy(cx as f32, cy as f32),
        outer,
        vec![
            GradientStop::new(0.0, color(mix_white(light, o.spark_white[0]), k)),
            GradientStop::new(
                core * o.spark_core as f32,
                color(mix_white(light, o.spark_white[1]), k),
            ),
            GradientStop::new(core, color(light, o.spark_glow[0] * k)),
            GradientStop::new((core + 1.0) / 2.0, color(light, o.spark_glow[1] * k)),
            GradientStop::new(1.0, color(light, 0.0)),
        ],
        SpreadMode::Pad,
        Transform::identity(),
    ) {
        paint.shader = shader;
    }
    paint.anti_alias = true;
    paint.blend_mode = tiny_skia::BlendMode::Plus;
    pixmap.fill_path(&circle, &paint, FillRule::Winding, transform, None);
}

/// A soft light (or shade) of `c` round a rounded rect, moved down by `drop` and
/// falling off as a square over `reach` px past its edge; none under the shape
/// itself, which is see-through. Blended as the window is composed: premultiplied.
fn halo(
    pixmap: &mut Pixmap,
    transform: Transform,
    (rect, radius): (Rect, f64),
    (drop, reach): (f64, f64),
    c: TokenColor,
    strength: f64,
) {
    let s = f64::from(transform.sx.abs().max(1e-3));
    if strength <= 0.0 || reach <= 0.0 || rect.w <= 0.0 || rect.h <= 0.0 {
        return;
    }
    let (cx, cy) = rect.center();
    let (dcx, dcy) = (
        cx * f64::from(transform.sx) + f64::from(transform.tx),
        cy * f64::from(transform.sy) + f64::from(transform.ty),
    );
    let half = (rect.w * s / 2.0, rect.h * s / 2.0);
    let r = (radius * s).clamp(0.0, half.0.min(half.1));
    let (reach, drop) = (reach * s, drop * s);
    // Past where its light adds under half a level, a pixel rounds back to what it
    // was: the halo stops there.
    let faint = (0.5 / 255.0 / strength).sqrt();
    if faint >= 1.0 {
        return;
    }
    let seen = reach * (1.0 - faint);
    let (pw, ph) = (i64::from(pixmap.width()), i64::from(pixmap.height()));
    let x0 = ((dcx - half.0 - seen).floor() as i64).clamp(0, pw);
    let x1 = ((dcx + half.0 + seen).ceil() as i64).clamp(0, pw);
    let y0 = ((dcy - half.1 - seen + drop.min(0.0)).floor() as i64).clamp(0, ph);
    let y1 = ((dcy + half.1 + seen + drop.max(0.0)).ceil() as i64).clamp(0, ph);
    // How far inside the lens `(dx, dy)` from its center lies (negative outside):
    // `lens::edge`'s distance, without its normal.
    let inset = |dx: f64, dy: f64| {
        let q = (dx.abs() - half.0 + r, dy.abs() - half.1 + r);
        let (ox, oy) = (q.0.max(0.0), q.1.max(0.0));
        r - (ox * ox + oy * oy).sqrt() - q.0.max(q.1).min(0.0)
    };
    let width = pw as usize;
    let rgb = [f64::from(c.r), f64::from(c.g), f64::from(c.b)];
    let data = pixmap.data_mut();
    // Half a pixel inside the lens nothing shows (it covers its own halo), so each row
    // skips the span its straight sides surely cover, a pixel short of their edges.
    let corner = r.max(0.5);
    let covered = |dy: f64| {
        let dy = dy.abs();
        if dy <= half.1 - corner {
            half.0 - 0.5 - 1.0
        } else if dy <= half.1 - 0.5 {
            half.0 - corner - 1.0
        } else {
            -1.0
        }
    };
    for y in y0..y1 {
        let fy = y as f64 + 0.5;
        let c = covered(fy - dcy);
        let (skip0, skip1) = if c > 0.0 {
            (
                ((dcx - c - 0.5).ceil() as i64).clamp(x0, x1),
                ((dcx + c - 0.5).floor() as i64 + 1).clamp(x0, x1),
            )
        } else {
            (x1, x1)
        };
        for x in (x0..skip0).chain(skip1.max(skip0)..x1) {
            let fx = x as f64 + 0.5;
            let inside = inset(fx - dcx, fy - dcy);
            if inside >= 0.5 {
                continue;
            }
            // Not dropped, the halo's shape is the lens's own.
            let outside = if drop == 0.0 {
                -inside
            } else {
                -inset(fx - dcx, fy - dcy - drop)
            };
            let fall = if outside <= 0.0 {
                1.0
            } else {
                let k = 1.0 - outside / reach;
                if k <= 0.0 {
                    continue;
                }
                k * k
            };
            let a = strength * fall * (0.5 - inside).clamp(0.0, 1.0);
            if a <= 0.0 {
                continue;
            }
            let i = (y as usize * width + x as usize) * 4;
            for ch in 0..3 {
                let under = f64::from(data[i + ch]);
                data[i + ch] = (rgb[ch] * a + under * (1.0 - a)).round().clamp(0.0, 255.0) as u8;
            }
            let under_a = f64::from(data[i + 3]);
            data[i + 3] = (255.0 * a + under_a * (1.0 - a)).round().clamp(0.0, 255.0) as u8;
        }
    }
}

/// The overlay light's color: the accent, or the warm light where something needs
/// a look.
pub(crate) fn tone_color(tokens: &Tokens, theme: Theme, tone: Tone) -> TokenColor {
    match tone {
        Tone::Accent => tokens.accent(theme),
        Tone::Warm => tokens.island_theme(theme).warm,
        Tone::Plain => white_ink(),
    }
}

/// `c` turned `k` of the way to white.
fn mix_white(c: TokenColor, k: f64) -> TokenColor {
    let k = k.clamp(0.0, 1.0);
    let ch = |v: u8| (f64::from(v) + (255.0 - f64::from(v)) * k).round() as u8;
    TokenColor {
        r: ch(c.r),
        g: ch(c.g),
        b: ch(c.b),
    }
}

/// `c` times `k`: below 1 dimmed, above lightened, each channel at most white.
fn scaled(c: TokenColor, k: f64) -> TokenColor {
    let k = k.max(0.0);
    let ch = |v: u8| (f64::from(v) * k).round().min(255.0) as u8;
    TokenColor {
        r: ch(c.r),
        g: ch(c.g),
        b: ch(c.b),
    }
}

/// White, as a token color.
fn white_ink() -> TokenColor {
    TokenColor {
        r: 255,
        g: 255,
        b: 255,
    }
}

/// Three box-blur passes approximate a Gaussian of the given radius.
pub fn box_blur(pixmap: &mut Pixmap, radius: usize) {
    if radius == 0 {
        return;
    }
    let (w, h) = (pixmap.width() as usize, pixmap.height() as usize);
    let data = pixmap.data_mut();
    let mut scratch = vec![0u8; data.len()];
    let r = (radius / 3).max(1);
    for _ in 0..3 {
        blur_pass(data, &mut scratch, w, h, r, true);
        blur_pass(&scratch, data, w, h, r, false);
    }
}

fn blur_pass(src: &[u8], dst: &mut [u8], w: usize, h: usize, r: usize, horizontal: bool) {
    let (outer, inner) = if horizontal { (h, w) } else { (w, h) };
    let index = |o: usize, i: usize| {
        if horizontal {
            (o * w + i) * 4
        } else {
            (i * w + o) * 4
        }
    };
    let window = (2 * r + 1) as u32;
    for o in 0..outer {
        let mut sum = [0u32; 4];
        for k in 0..window as usize {
            let i = k.saturating_sub(r).min(inner - 1);
            let p = index(o, i);
            for c in 0..4 {
                sum[c] += u32::from(src[p + c]);
            }
        }
        for i in 0..inner {
            let p = index(o, i);
            for c in 0..4 {
                dst[p + c] = (sum[c] / window) as u8;
            }
            let out = index(o, i.saturating_sub(r));
            let into = index(o, (i + r + 1).min(inner - 1));
            for c in 0..4 {
                sum[c] = sum[c] + u32::from(src[into + c]) - u32::from(src[out + c]);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{WORK, par_bands, transpose};

    /// However the rows are split, each is handed out once, at its own
    /// index: a pass sees the same rows it would on one thread.
    #[test]
    fn bands_hand_out_every_row_once_at_its_index() {
        for lines in [0, 1, 2, 7, 64, 333] {
            for stride in [1, 3, 256] {
                for work in [0, WORK, WORK * 3, WORK * 1000] {
                    let mut data = vec![0u64; lines * stride];
                    par_bands(&mut data, stride, work, |at, band| {
                        for (i, line) in band.chunks_exact_mut(stride).enumerate() {
                            for v in line {
                                *v += 1 + 1000 * (at + i) as u64;
                            }
                        }
                    });
                    for (y, line) in data.chunks_exact(stride).enumerate() {
                        let want = 1 + 1000 * y as u64;
                        assert!(
                            line.iter().all(|&v| v == want),
                            "{lines} rows of {stride}, work {work}: row {y}"
                        );
                    }
                }
            }
        }
    }

    /// a picture faded over another (a slideshow's leaving slide) mixes
    /// with it as light, alike on both themes; faded on the page, it reads as the
    /// snapshots show it over the theme's ground, so there it follows the theme.
    #[test]
    fn a_picture_over_a_picture_mixes_as_light_whatever_the_theme() {
        use crate::scene::{Item, Picture, Rect, Scene, WHOLE};
        use glint_core::tokens::{Theme, Tokens};
        let tokens = Tokens::builtin();
        let flat = |key, [b, g, r]: [u8; 3]| Picture {
            key,
            width: 4,
            height: 4,
            bgra: [b, g, r, 255].repeat(16).into(),
        };
        let image = |id, picture, opacity, on_picture| Item::Image {
            id,
            rect: Rect::new(8.0, 8.0, 16.0, 16.0),
            chamfer: 0.0,
            radius: 0.0,
            picture,
            opacity,
            blur: 0.0,
            clip: None,
            uv: WHOLE,
            turn: None,
            on_picture,
        };
        let (teal, orange) = ([120, 120, 30], [40, 130, 240]);
        let middle = |theme, on_picture| {
            let scene = Scene {
                width: 32.0,
                height: 32.0,
                backdrop: vec![
                    image("next slide", flat(1, teal), 1.0, false),
                    image("slide", flat(2, orange), 0.5, on_picture),
                ],
                insets: Vec::new(),
                items: Vec::new(),
                fades: Vec::new(),
                sky: crate::sky::Sky::default(),
                pointer: None,
            };
            let mut pixmap = tiny_skia::Pixmap::new(32, 32).expect("pixmap");
            super::draw_scene(
                &mut pixmap,
                &scene,
                &tokens,
                theme,
                tiny_skia::Transform::identity(),
            );
            let c = pixmap.pixel(16, 16).expect("in");
            [c.red(), c.green(), c.blue()]
        };
        let lit = middle(Theme::Dark, true);
        assert_eq!(lit, middle(Theme::Light, true));
        // Half of each, in linear light (sRGB channels red, green, blue).
        let linear = |c: u8| ((f64::from(c) / 255.0 + 0.055) / 1.055).powf(2.4);
        let srgb = |l: f64| (1.055 * l.powf(1.0 / 2.4) - 0.055) * 255.0;
        let (t, o) = ([30u8, 120, 120], [240u8, 130, 40]);
        for ch in 0..3 {
            let want = srgb((linear(t[ch]) + linear(o[ch])) / 2.0);
            assert!((f64::from(lit[ch]) - want).abs() <= 1.0, "{lit:?} {ch}");
        }
        assert_ne!(middle(Theme::Dark, false), middle(Theme::Light, false));
    }

    #[test]
    fn a_transpose_twice_is_the_samples_back() {
        let (w, h) = (5, 3);
        let px: Vec<[f32; 3]> = (0..w * h).map(|i| [i as f32, 0.5, -(i as f32)]).collect();
        let across = transpose(&px, w, h);
        assert_eq!(across[1], px[w], "the first column's second sample");
        assert_eq!(transpose(&across, h, w), px);
    }
}
