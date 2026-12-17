//! Text: Inter, with Geist Mono for data labels,
//! embedded, shaped by cosmic-text and rasterized by swash. Both renderers draw the
//! same glyph masks. The snapshots blend them in sRGB; the window blends in linear
//! light, and corrects each edge for what it stands on ([`crate::blend::cover`]),
//! so a snapshot shows the text the window shows.
//!
//! Runs are shaped at physical pixels (`size * scale`), so glyphs stay crisp at any
//! display scale. [`Fonts::embedded`] knows only the embedded face, so snapshots are
//! the same on every OS; [`Fonts::with_system`] adds the system's fonts as fallback,
//! for game names in other scripts.

use std::collections::HashMap;
use std::sync::Arc;

use cosmic_text::{
    Attrs, Buffer, CacheKey, Family, FontSystem, Metrics, Shaping, SwashCache, SwashContent, fontdb,
};
use serde::Serialize;

/// The face's family name.
pub const FAMILY: &str = "Inter";
/// The data labels' family name.
pub const MONO_FAMILY: &str = "Geist Mono";

const LIGHT: &[u8] = include_bytes!("../fonts/Inter-Light.ttf");
const MONO: &[u8] = include_bytes!("../fonts/GeistMono-Medium.ttf");
const REGULAR: &[u8] = include_bytes!("../fonts/Inter-Regular.ttf");
const MEDIUM: &[u8] = include_bytes!("../fonts/Inter-Medium.ttf");
const SEMIBOLD: &[u8] = include_bytes!("../fonts/Inter-SemiBold.ttf");

/// Inter's figures set tabular (`tabular-nums`): a
/// figure that changes keeps its width, and figures line up in a column.
fn tabular() -> cosmic_text::FontFeatures {
    let mut features = cosmic_text::FontFeatures::new();
    features.enable(cosmic_text::FeatureTag::new(b"tnum"));
    features
}

/// How heavy a run is.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Weight {
    /// Names, numbers and labels.
    #[default]
    Regular,
    /// Titles, a control's value and what must stand out a little.
    Medium,
    /// What is selected, and the one word that must carry.
    SemiBold,
    /// A measurement shown large: thin figures.
    Light,
    /// A data label: Geist Mono Medium, set in capitals by the caller.
    Mono,
}

impl Weight {
    fn css(self) -> cosmic_text::Weight {
        match self {
            Weight::Regular => cosmic_text::Weight::NORMAL,
            Weight::Medium | Weight::Mono => cosmic_text::Weight::MEDIUM,
            Weight::SemiBold => cosmic_text::Weight::SEMIBOLD,
            Weight::Light => cosmic_text::Weight::LIGHT,
        }
    }

    fn family(self) -> &'static str {
        match self {
            Weight::Mono => MONO_FAMILY,
            Weight::Regular | Weight::Medium | Weight::SemiBold | Weight::Light => FAMILY,
        }
    }
}

/// One glyph of a run, at its pen position in physical pixels from the run's
/// top-left corner (the baseline is inside).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PlacedGlyph {
    /// Which glyph, at which size and subpixel offset.
    pub key: CacheKey,
    /// Pen x, physical px.
    pub x: i32,
    /// Baseline y, physical px.
    pub y: i32,
}

/// A shaped line of text.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct TextRun {
    /// The text.
    pub text: String,
    /// Size, logical px.
    pub size: f32,
    /// Weight.
    pub weight: Weight,
    /// Physical px per logical px it was shaped at.
    pub scale: f32,
    /// Advance width, logical px.
    pub width: f32,
    /// Line height, logical px.
    pub height: f32,
    /// The glyphs.
    #[serde(skip)]
    pub glyphs: Vec<PlacedGlyph>,
}

/// A glyph's coverage: one byte per pixel, `left`/`top` from the pen position (top
/// is up from the baseline).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GlyphMask {
    /// Left edge from the pen x, px.
    pub left: i32,
    /// Top edge above the baseline, px.
    pub top: i32,
    /// Width, px.
    pub width: u32,
    /// Height, px.
    pub height: u32,
    /// Coverage, row by row.
    pub alpha: Vec<u8>,
}

/// Fonts, shaping and glyph masks.
pub struct Fonts {
    system: FontSystem,
    swash: SwashCache,
    masks: HashMap<CacheKey, Option<Arc<GlyphMask>>>,
}

impl Fonts {
    /// Only the embedded face: the same text on every OS (snapshots, tests).
    pub fn embedded() -> Self {
        Self::with_db(embedded_db())
    }

    /// The embedded face first, then the system's fonts as fallback.
    pub fn with_system() -> Self {
        let mut db = embedded_db();
        db.load_system_fonts();
        Self::with_db(db)
    }

    fn with_db(db: fontdb::Database) -> Self {
        Self {
            system: FontSystem::new_with_locale_and_db("en-US".into(), db),
            swash: SwashCache::new(),
            masks: HashMap::new(),
        }
    }

    /// `text` on one line, at `size` logical px, shaped for `scale` physical px per
    /// logical px.
    pub fn layout(
        &mut self,
        text: &str,
        size: f32,
        weight: Weight,
        line: f32,
        scale: f32,
    ) -> TextRun {
        self.layout_tracked(text, size, weight, line, scale, 0.0)
    }

    /// [`Fonts::layout`] with `tracking` em added between letters. The width is
    /// the ink's: no tracking after the last letter, so the run ends where it reads.
    pub fn layout_tracked(
        &mut self,
        text: &str,
        size: f32,
        weight: Weight,
        line: f32,
        scale: f32,
        tracking: f32,
    ) -> TextRun {
        let px = size * scale;
        let metrics = Metrics::new(px, px * line);
        let mut buffer = Buffer::new(&mut self.system, metrics);
        buffer.set_size(None, None);
        let mut attrs = Attrs::new()
            .family(Family::Name(weight.family()))
            .weight(weight.css());
        if weight != Weight::Mono {
            attrs = attrs.font_features(tabular());
        }
        if tracking != 0.0 {
            attrs = attrs.letter_spacing(tracking);
        }
        buffer.set_text(text, &attrs, Shaping::Advanced, None);
        buffer.shape_until_scroll(&mut self.system, false);
        let mut glyphs = Vec::new();
        let mut width = 0.0f32;
        for run in buffer.layout_runs() {
            width = width.max(run.line_w);
            for glyph in run.glyphs {
                let physical = glyph.physical((0.0, 0.0), 1.0);
                glyphs.push(PlacedGlyph {
                    key: physical.cache_key,
                    x: physical.x,
                    y: physical.y + run.line_y.round() as i32,
                });
            }
        }
        if !glyphs.is_empty() {
            width -= tracking * px;
        }
        TextRun {
            text: text.to_owned(),
            size,
            weight,
            scale,
            width: width.max(0.0) / scale,
            height: size * line,
            glyphs,
        }
    }

    /// A glyph's coverage mask, rasterized once and kept.
    pub fn mask(&mut self, key: CacheKey) -> Option<Arc<GlyphMask>> {
        if let Some(mask) = self.masks.get(&key) {
            return mask.clone();
        }
        let mask = self
            .swash
            .get_image_uncached(&mut self.system, key)
            .and_then(|image| {
                let (w, h) = (image.placement.width, image.placement.height);
                let alpha = match image.content {
                    SwashContent::Mask => image.data,
                    // A color glyph (emoji in a fallback font): its alpha.
                    SwashContent::Color => {
                        image.data.as_chunks::<4>().0.iter().map(|p| p[3]).collect()
                    }
                    SwashContent::SubpixelMask => image
                        .data
                        .as_chunks::<4>()
                        .0
                        .iter()
                        .map(|p| p[0].max(p[1]).max(p[2]))
                        .collect(),
                };
                (alpha.len() == (w * h) as usize).then(|| {
                    Arc::new(GlyphMask {
                        left: image.placement.left,
                        top: image.placement.top,
                        width: w,
                        height: h,
                        alpha,
                    })
                })
            });
        self.masks.insert(key, mask.clone());
        mask
    }
}

/// How a Studio text source's words look.
#[derive(Clone, Debug, PartialEq, Eq)]
#[expect(
    clippy::struct_excessive_bools,
    reason = "four switches Studio sets one by one, each on its own"
)]
pub struct Caption {
    /// The words; each line break starts a line.
    pub words: String,
    /// The letters' color.
    pub rgb: [u8; 3],
    /// The face's heaviest weight.
    pub bold: bool,
    /// An edge around the letters, dark around light letters and light around dark.
    pub outline: bool,
    /// A shadow down and to the right.
    pub shadow: bool,
    /// Each line centred on the longest, as a title's are; else each
    /// starts at the left.
    pub centered: bool,
}

impl Caption {
    /// An edit's title: white and bold, with an edge and a shadow, so it
    /// reads over any picture. The preview and the export draw it alike.
    pub fn title(words: &str) -> Self {
        Self {
            words: words.to_owned(),
            rgb: [255, 255, 255],
            bold: true,
            outline: true,
            shadow: true,
            centered: true,
        }
    }

    /// A text source's words and look.
    pub fn of(source: &glint_core::scene::Source) -> Self {
        let [r, g, b, _] = glint_core::scene::parse_color(&source.color);
        Self {
            words: source.text.words.clone(),
            rgb: [r, g, b],
            bold: source.text.bold,
            outline: source.text.outline,
            shadow: source.text.shadow,
            centered: false,
        }
    }
}

/// Words drawn into pixels.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Captioned {
    /// Width in pixels.
    pub width: u32,
    /// Height in pixels.
    pub height: u32,
    /// Straight BGRA, row by row.
    pub bgra: Vec<u8>,
}

/// A caption's line, in ems.
const CAPTION_LINE: f32 = 1.25;
/// The outline's width, in ems.
const CAPTION_OUTLINE: f32 = 0.08;
/// How far the shadow falls, down and to the right, in ems.
const CAPTION_SHADOW: f32 = 0.06;
/// How dark the shadow is.
const CAPTION_SHADOW_ALPHA: f32 = 0.6;
/// The widest caption drawn, px: the compositor's largest texture is wider.
const CAPTION_WIDEST: u32 = 8192;

impl Fonts {
    /// `caption` drawn `height` px tall: all its lines, with room for the outline
    /// and the shadow, as wide as its longest line. `None` with no words, or too
    /// small to draw.
    #[expect(
        clippy::too_many_lines,
        reason = "a caption's lines, edge and shadow, in the order they stack"
    )]
    pub fn caption(&mut self, caption: &Caption, height: u32) -> Option<Captioned> {
        if caption.words.trim().is_empty() {
            return None;
        }
        let lines = caption.words.split('\n').count().max(1) as f32;
        let outline = if caption.outline {
            CAPTION_OUTLINE
        } else {
            0.0
        };
        let fall = if caption.shadow { CAPTION_SHADOW } else { 0.0 };
        let px = height as f32 / (lines * CAPTION_LINE + 2.0 * (outline + fall));
        if px < 1.0 {
            return None;
        }
        let weight = if caption.bold {
            Weight::SemiBold
        } else {
            Weight::Regular
        };
        let mut buffer = Buffer::new(&mut self.system, Metrics::new(px, px * CAPTION_LINE));
        buffer.set_size(None, None);
        let attrs = Attrs::new()
            .family(Family::Name(FAMILY))
            .weight(weight.css());
        buffer.set_text(&caption.words, &attrs, Shaping::Advanced, None);
        buffer.shape_until_scroll(&mut self.system, false);
        let mut glyphs = Vec::new();
        let mut width = 0.0f32;
        let mut lines = Vec::new();
        for run in buffer.layout_runs() {
            width = width.max(run.line_w);
            for glyph in run.glyphs {
                let physical = glyph.physical((0.0, 0.0), 1.0);
                glyphs.push((
                    physical.cache_key,
                    physical.x,
                    physical.y + run.line_y.round() as i32,
                    lines.len(),
                ));
            }
            lines.push(run.line_w);
        }
        // Centred lines move right by half what they fall short of the longest.
        let shifts: Vec<i32> = lines
            .iter()
            .map(|w| {
                if caption.centered {
                    ((width - w) / 2.0).round() as i32
                } else {
                    0
                }
            })
            .collect();
        let pad = ((outline + fall) * px).ceil() as i32;
        let w = (width.ceil() as u32 + 2 * pad as u32).clamp(1, CAPTION_WIDEST);
        let h = height;
        let (wi, hi) = (w as i32, h as i32);
        let mut ink = vec![0.0f32; (w * h) as usize];
        for (key, x, y, line) in glyphs {
            let Some(mask) = self.mask(key) else {
                continue;
            };
            let x = x + shifts.get(line).copied().unwrap_or(0);
            let (gx, gy) = (pad + x + mask.left, pad + y - mask.top);
            for my in 0..mask.height as i32 {
                for mx in 0..mask.width as i32 {
                    let (px_x, px_y) = (gx + mx, gy + my);
                    if px_x < 0 || px_y < 0 || px_x >= wi || px_y >= hi {
                        continue;
                    }
                    let a = f32::from(mask.alpha[(my * mask.width as i32 + mx) as usize]) / 255.0;
                    let at = (px_y * wi + px_x) as usize;
                    ink[at] = (ink[at] + a).min(1.0);
                }
            }
        }
        let edge = if caption.outline {
            outlined(&ink, w as usize, h as usize, CAPTION_OUTLINE * px)
        } else {
            ink.clone()
        };
        let fall_px = (fall * px).round() as usize;
        let [r, g, b] = caption.rgb.map(|c| f32::from(c) / 255.0);
        let light = 0.2126 * r + 0.7152 * g + 0.0722 * b > 0.5;
        let rim = if light { 0.0 } else { 1.0 };
        let mut bgra = Vec::with_capacity((w * h * 4) as usize);
        let (w, h) = (w as usize, h as usize);
        for y in 0..h {
            for x in 0..w {
                let at = y * w + x;
                // Back to front: the shadow, the outline, the letters.
                let shade = if caption.shadow && x >= fall_px && y >= fall_px {
                    edge[(y - fall_px) * w + x - fall_px] * CAPTION_SHADOW_ALPHA
                } else {
                    0.0
                };
                let mut out = ([0.0f32; 3], shade);
                let layers = [
                    (caption.outline, [rim; 3], edge[at]),
                    (true, [r, g, b], ink[at]),
                ];
                for (_, color, a) in layers.into_iter().filter(|(on, ..)| *on) {
                    let alpha = a + out.1 * (1.0 - a);
                    if alpha > 0.0 {
                        for (channel, top) in out.0.iter_mut().zip(color) {
                            *channel = (top * a + *channel * out.1 * (1.0 - a)) / alpha;
                        }
                    }
                    out.1 = alpha;
                }
                let byte = |v: f32| (v * 255.0).round().clamp(0.0, 255.0) as u8;
                bgra.extend_from_slice(&[
                    byte(out.0[2]),
                    byte(out.0[1]),
                    byte(out.0[0]),
                    byte(out.1),
                ]);
            }
        }
        Some(Captioned {
            width: w as u32,
            height: h as u32,
            bgra,
        })
    }
}

/// `ink` grown by `width` px all round: coverage from each pixel's distance to the
/// nearest inked one (two passes of a chamfer distance), soft at its edge.
fn outlined(ink: &[f32], w: usize, h: usize, width: f32) -> Vec<f32> {
    const DIAGONAL: f32 = std::f32::consts::SQRT_2;
    let mut d: Vec<f32> = ink
        .iter()
        .map(|&a| if a >= 0.5 { 0.0 } else { f32::MAX })
        .collect();
    let relax = |d: &mut Vec<f32>, x: usize, y: usize, nx: isize, ny: isize, cost: f32| {
        let (nx, ny) = (x as isize + nx, y as isize + ny);
        if nx < 0 || ny < 0 || nx >= w as isize || ny >= h as isize {
            return;
        }
        let near = d[ny as usize * w + nx as usize];
        if near < f32::MAX && near + cost < d[y * w + x] {
            d[y * w + x] = near + cost;
        }
    };
    for y in 0..h {
        for x in 0..w {
            relax(&mut d, x, y, -1, 0, 1.0);
            relax(&mut d, x, y, 0, -1, 1.0);
            relax(&mut d, x, y, -1, -1, DIAGONAL);
            relax(&mut d, x, y, 1, -1, DIAGONAL);
        }
    }
    for y in (0..h).rev() {
        for x in (0..w).rev() {
            relax(&mut d, x, y, 1, 0, 1.0);
            relax(&mut d, x, y, 0, 1, 1.0);
            relax(&mut d, x, y, 1, 1, DIAGONAL);
            relax(&mut d, x, y, -1, 1, DIAGONAL);
        }
    }
    d.iter()
        .zip(ink)
        .map(|(&d, &a)| (width + 0.5 - d).clamp(0.0, 1.0).max(a))
        .collect()
}

fn embedded_db() -> fontdb::Database {
    let mut db = fontdb::Database::new();
    // Read where they lie in the program, not copied: each copy was 1.8 MB of every
    // process's own memory, once per `Fonts`.
    for face in [LIGHT, REGULAR, MEDIUM, SEMIBOLD, MONO] {
        db.load_font_source(fontdb::Source::Binary(Arc::new(face)));
    }
    db.set_sans_serif_family(FAMILY);
    db
}

#[cfg(test)]
mod tests {
    use super::*;

    fn caption(words: &str) -> Caption {
        Caption {
            words: words.into(),
            rgb: [255, 255, 255],
            bold: false,
            outline: false,
            shadow: false,
            centered: false,
        }
    }

    fn pixel(c: &Captioned, x: u32, y: u32) -> [u8; 4] {
        let at = ((y * c.width + x) * 4) as usize;
        [c.bgra[at], c.bgra[at + 1], c.bgra[at + 2], c.bgra[at + 3]]
    }

    #[test]
    fn a_caption_is_as_tall_as_asked_and_as_wide_as_its_words() {
        let mut fonts = Fonts::embedded();
        assert_eq!(fonts.caption(&caption("  "), 100), None);
        let short = fonts.caption(&caption("GG"), 100).expect("drawn");
        let long = fonts.caption(&caption("Good game"), 100).expect("drawn");
        assert_eq!((short.height, long.height), (100, 100));
        assert!(long.width > 2 * short.width);
        assert_eq!(long.bgra.len(), (long.width * long.height * 4) as usize);
        // Two lines in the same height: narrower, each line half as tall.
        let two = fonts.caption(&caption("Good\ngame"), 100).expect("drawn");
        assert!(two.width < long.width / 2 + long.width / 8);
        assert_eq!(fonts.caption(&caption("Good game"), 100), Some(long));
    }

    #[test]
    fn a_title_s_lines_are_centred_on_the_longest() {
        let mut fonts = Fonts::embedded();
        let left = caption("I\nIIIIIIII");
        let centred = Caption {
            centered: true,
            ..left.clone()
        };
        let first_ink = |c: &Captioned| {
            (0..c.width)
                .find(|x| (0..c.height / 2).any(|y| pixel(c, *x, y)[3] > 0))
                .expect("the first line has ink")
        };
        let a = fonts.caption(&left, 100).expect("drawn");
        let b = fonts.caption(&centred, 100).expect("drawn");
        assert_eq!((a.width, a.height), (b.width, b.height));
        assert!(first_ink(&a) < a.width / 4, "{}", first_ink(&a));
        let middle = i64::from(b.width / 2) - i64::from(first_ink(&b));
        assert!((0..b.width as i64 / 8).contains(&middle), "{middle}");
    }

    #[test]
    fn a_caption_s_outline_and_shadow_stand_off_its_letters() {
        let mut fonts = Fonts::embedded();
        let plain = fonts.caption(&caption("I"), 100).expect("drawn");
        // White letters: every inked pixel is white.
        assert!((0..plain.height).all(|y| (0..plain.width).all(|x| {
            let p = pixel(&plain, x, y);
            p[3] < 128 || p[..3] == [255; 3]
        })));
        let mut look = caption("I");
        look.outline = true;
        let edged = fonts.caption(&look, 100).expect("drawn");
        let dark = (0..edged.height)
            .flat_map(|y| (0..edged.width).map(move |x| (x, y)))
            .filter(|&(x, y)| {
                let p = pixel(&edged, x, y);
                p[3] > 200 && p[2] < 40
            })
            .count();
        assert!(dark > 0, "white letters get a dark edge");
        let mut dark_letters = look.clone();
        dark_letters.rgb = [0, 0, 0];
        let light = fonts.caption(&dark_letters, 100).expect("drawn");
        assert!(
            (0..light.height).any(|y| (0..light.width).any(|x| {
                let p = pixel(&light, x, y);
                p[3] > 200 && p[2] > 215
            })),
            "dark letters get a light edge"
        );
        look.outline = false;
        look.shadow = true;
        let shaded = fonts.caption(&look, 100).expect("drawn");
        assert!(
            (0..shaded.height).any(|y| (0..shaded.width).any(|x| {
                let p = pixel(&shaded, x, y);
                p[3] > 100 && p[3] < 200 && p[2] < 40
            })),
            "a soft dark shadow"
        );
    }

    #[test]
    fn runs_are_shaped_and_measured_the_same_every_time() {
        let mut fonts = Fonts::embedded();
        let a = fonts.layout("1920 × 1080", 15.0, Weight::Regular, 1.25, 1.0);
        let b = fonts.layout("1920 × 1080", 15.0, Weight::Regular, 1.25, 1.0);
        assert_eq!(a, b);
        assert!(!a.glyphs.is_empty());
        assert!(a.width > 60.0 && a.width < 120.0, "{}", a.width);
        assert_eq!(a.height, 15.0 * 1.25);
        // Each weight is its own face (heavier is wider); twice the scale is the same
        // logical width.
        let mut word = |w: Weight| fonts.layout("Studio System", 15.0, w, 1.25, 1.0).width;
        let (regular, medium, semi) = (
            word(Weight::Regular),
            word(Weight::Medium),
            word(Weight::SemiBold),
        );
        assert!(
            regular < medium && medium < semi,
            "{regular} {medium} {semi}"
        );
        let hi = fonts.layout("1920 × 1080", 15.0, Weight::Regular, 1.25, 2.0);
        assert!(
            (hi.width - a.width).abs() < 1.5,
            "{} vs {}",
            hi.width,
            a.width
        );
    }

    #[test]
    fn light_is_its_own_face_and_mono_sets_every_letter_the_same_width_tracked_out() {
        let mut fonts = Fonts::embedded();
        let light = fonts.layout("1480", 28.0, Weight::Light, 1.25, 1.0);
        let regular = fonts.layout("1480", 28.0, Weight::Regular, 1.25, 1.0);
        assert_ne!(light.glyphs[0].key, regular.glyphs[0].key);
        // Figures are tabular: within a weight every figure is as wide as the
        // next, so a number that changes keeps its width.
        let ones = fonts.layout("1111", 28.0, Weight::Regular, 1.25, 1.0);
        let eights = fonts.layout("8888", 28.0, Weight::Regular, 1.25, 1.0);
        assert!(
            (ones.width - eights.width).abs() < 0.01,
            "{} {}",
            ones.width,
            eights.width
        );
        let thin_ones = fonts.layout("1111", 28.0, Weight::Light, 1.25, 1.0);
        let thin_eights = fonts.layout("8888", 28.0, Weight::Light, 1.25, 1.0);
        assert!((thin_ones.width - thin_eights.width).abs() < 0.01);
        let mut ink = |run: &TextRun| -> u64 {
            run.glyphs
                .iter()
                .filter_map(|g| fonts.mask(g.key))
                .map(|m| m.alpha.iter().map(|a| u64::from(*a)).sum::<u64>())
                .sum()
        };
        let (thin, plain) = (ink(&light), ink(&regular));
        assert!(thin * 10 < plain * 9, "{thin} {plain}");
        let narrow = fonts.layout("IIII", 12.0, Weight::Mono, 1.25, 1.0).width;
        let wide = fonts.layout("MMMM", 12.0, Weight::Mono, 1.25, 1.0).width;
        assert!(
            (narrow - wide).abs() < 0.01,
            "{narrow} {wide}: not monospaced"
        );
        let tracked = fonts.layout_tracked("MMMM", 12.0, Weight::Mono, 1.25, 1.0, 0.14);
        // Three gaps of 0.14 em: none after the last letter.
        assert!(
            (tracked.width - wide - 3.0 * 0.14 * 12.0).abs() < 0.05,
            "{}",
            tracked.width
        );
    }

    #[test]
    fn glyph_masks_have_ink() {
        let mut fonts = Fonts::embedded();
        let run = fonts.layout("Glint", 20.0, Weight::SemiBold, 1.25, 1.0);
        let ink: u64 = run
            .glyphs
            .iter()
            .filter_map(|g| fonts.mask(g.key))
            .map(|m| m.alpha.iter().map(|a| u64::from(*a)).sum::<u64>())
            .sum();
        assert!(ink > 10_000, "{ink}");
    }
}
