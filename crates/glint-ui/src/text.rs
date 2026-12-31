//! Text: Inter, with Geist Mono for data labels,
//! embedded, shaped by cosmic-text and rasterized by swash. Both renderers draw the
//! same glyph masks. The snapshots blend them in sRGB; the window blends in linear
//! light, and corrects each edge for what it stands on ([`crate::blend::cover`]),
//! so a snapshot shows the text the window shows.
//!
//! Runs are shaped at physical pixels (`size * scale`), so glyphs stay crisp at any
//! display scale. [`Fonts::embedded`] knows only the embedded face, so snapshots are
//! the same on every OS; [`Fonts::with_system`] adds the system's fonts as fallback,
//! for game names in other scripts, and sets the words in the family the user chose
//! ([`FAMILIES`]) where this PC has it.

use std::collections::HashMap;
use std::sync::Arc;

use cosmic_text::{
    Attrs, Buffer, CacheKey, Command, Family, FontSystem, Metrics, Shaping, SwashCache,
    SwashContent, fontdb,
};
use serde::Serialize;

/// The face's family name.
pub const FAMILY: &str = "Inter";
/// The data labels' family name.
pub const MONO_FAMILY: &str = "Geist Mono";

/// The families offered for the app's words: Glint's own two, then those a PC may have
/// that read well small on a screen, the ones someone installed before Windows' own.
const FAMILIES: [&str; 25] = [
    FAMILY,
    MONO_FAMILY,
    "Atkinson Hyperlegible",
    "IBM Plex Sans",
    "JetBrains Mono",
    "Lato",
    "Montserrat",
    "Nunito",
    "Open Sans",
    "OpenDyslexic",
    "Poppins",
    "Roboto",
    "Rubik",
    "Work Sans",
    "Segoe UI",
    "Aptos",
    "Bahnschrift",
    "Calibri",
    "Century Gothic",
    "Trebuchet MS",
    "Verdana",
    "Georgia",
    "Comic Sans MS",
    "Consolas",
    "Cascadia Mono",
];
/// The most offered at once: what a menu shows whole in the smallest window.
pub const MOST_OFFERED: usize = 16;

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
    /// Every weight.
    const ALL: [Weight; 5] = [
        Weight::Regular,
        Weight::Medium,
        Weight::SemiBold,
        Weight::Light,
        Weight::Mono,
    ];

    /// The embedded face it is drawn in.
    fn face(self) -> &'static [u8] {
        match self {
            Weight::Regular => REGULAR,
            Weight::Medium => MEDIUM,
            Weight::SemiBold => SEMIBOLD,
            Weight::Light => LIGHT,
            Weight::Mono => MONO,
        }
    }

    fn css(self) -> cosmic_text::Weight {
        match self {
            Weight::Regular => cosmic_text::Weight::NORMAL,
            Weight::Medium | Weight::Mono => cosmic_text::Weight::MEDIUM,
            Weight::SemiBold => cosmic_text::Weight::SEMIBOLD,
            Weight::Light => cosmic_text::Weight::LIGHT,
        }
    }

    /// The weight of the system's faces beside it: they come regular and bold.
    fn beside(self) -> cosmic_text::Weight {
        match self {
            Weight::SemiBold => cosmic_text::Weight::BOLD,
            Weight::Regular | Weight::Medium | Weight::Light | Weight::Mono => {
                cosmic_text::Weight::NORMAL
            }
        }
    }

    fn family(self) -> &'static str {
        match self {
            Weight::Mono => MONO_FAMILY,
            Weight::Regular | Weight::Medium | Weight::SemiBold | Weight::Light => FAMILY,
        }
    }
}

/// The family the user chose, in place of Glint's own.
#[derive(Clone, Debug)]
struct Chosen {
    family: &'static str,
    /// The weight it has nearest each of [`Weight::ALL`]: one it has not would be
    /// looked for in every other family.
    weights: [cosmic_text::Weight; Weight::ALL.len()],
    /// The letters its regular face has, in runs from a first to a last.
    letters: Vec<(u32, u32)>,
    /// Its size, a share of the size asked for: a wide face is set smaller, so words
    /// take no more room than they do in Glint's own.
    fit: f32,
}

impl Chosen {
    fn has(&self, c: char) -> bool {
        let c = u32::from(c);
        let at = self.letters.partition_point(|(first, _)| *first <= c);
        at > 0 && c <= self.letters[at - 1].1
    }
}

/// Every letter `face` has, in runs from a first to a last, ascending.
fn letters(face: &ttf_parser::Face<'_>) -> Vec<(u32, u32)> {
    let mut all = Vec::new();
    for table in face.tables().cmap.into_iter().flat_map(|c| c.subtables) {
        if table.is_unicode() {
            table.codepoints(|c| all.push(c));
        }
    }
    all.sort_unstable();
    all.dedup();
    let mut runs: Vec<(u32, u32)> = Vec::new();
    for c in all {
        match runs.last_mut() {
            Some((_, last)) if *last + 1 == c => *last = c,
            _ => runs.push((c, c)),
        }
    }
    runs
}

/// What a family's width is measured on: letters, a figure and marks as the app has
/// them.
const MEASURE: &str = "Settings Quality 1080p 0:30 Hamburgefonstiv";
/// The least a wide family is set at, a share of the size asked for: smaller, it
/// would not be read.
const LEAST_FIT: f32 = 0.8;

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

/// How far from the size it was shaped for a run may be drawn and still have its glyphs
/// land on whole pixels.
pub const SHAPED_FOR: f32 = 1e-3;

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
    chosen: Option<Arc<Chosen>>,
    offered: Vec<&'static str>,
}

impl std::fmt::Debug for Fonts {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Fonts({})", self.family())
    }
}

impl Fonts {
    /// Only the embedded face: the same text on every OS (snapshots, tests).
    pub fn embedded() -> Self {
        Self::with_db(embedded_db())
    }

    /// The embedded face first, then the system's fonts as fallback: on Windows
    /// those of [`SYSTEM`] alone. Words are set in `family`, where it is one of
    /// [`FAMILIES`] and this PC has it.
    pub fn with_system(family: &str) -> Self {
        let mut db = embedded_db();
        db.load_system_fonts();
        let offered = |f: &&'static str| upright(&db, f).next().is_some();
        let offered = FAMILIES.into_iter().filter(offered);
        let offered = offered.take(MOST_OFFERED).collect();
        if cfg!(windows) {
            keep_fallbacks(&mut db, family);
        }
        let mut fonts = Self::with_db(db);
        fonts.offered = offered;
        fonts.choose(family);
        fonts
    }

    /// Which of [`FAMILIES`] this PC has, in their order.
    pub fn offered(&self) -> &[&'static str] {
        &self.offered
    }

    /// The family words are set in.
    pub fn family(&self) -> &'static str {
        self.chosen.as_ref().map_or(FAMILY, |c| c.family)
    }

    /// Sets words in `family`, or in Glint's own where it is not one offered or not
    /// here.
    fn choose(&mut self, family: &str) {
        self.chosen = None;
        let Some(family) = FAMILIES.into_iter().find(|f| *f == family && *f != FAMILY) else {
            return;
        };
        let faces: Vec<(fontdb::ID, cosmic_text::Weight)> = upright(self.system.db(), family)
            .map(|f| (f.id, f.weight))
            .collect();
        let nearest = |to: cosmic_text::Weight| {
            let near = |(_, w): &&(fontdb::ID, cosmic_text::Weight)| w.0.abs_diff(to.0);
            faces.iter().min_by_key(near).copied()
        };
        let Some((regular, _)) = nearest(cosmic_text::Weight::NORMAL) else {
            return;
        };
        let read = |data: &[u8], index: u32| {
            let face = ttf_parser::Face::parse(data, index).ok()?;
            Some(letters(&face))
        };
        let Some(letters) = self.system.db().with_face_data(regular, read).flatten() else {
            return;
        };
        let own = self.width_of(MEASURE);
        let mut chosen = Chosen {
            family,
            weights: Weight::ALL.map(|w| nearest(w.css()).map_or(w.css(), |(_, w)| w)),
            letters,
            fit: 1.0,
        };
        self.chosen = Some(Arc::new(chosen.clone()));
        chosen.fit = (own / self.width_of(MEASURE).max(1.0)).clamp(LEAST_FIT, 1.0);
        self.chosen = Some(Arc::new(chosen));
    }

    /// How wide `text` is at its widest weight, at a size large enough to tell.
    fn width_of(&mut self, text: &str) -> f32 {
        let weights = [Weight::Regular, Weight::Medium, Weight::SemiBold];
        let widths = weights.map(|w| self.layout(text, 100.0, w, 1.0, 1.0).width);
        widths.into_iter().fold(0.0, f32::max)
    }

    /// Uses every weight once, and looks up the system's faces beside each: the first
    /// use of a weight goes through every face, on disk too.
    pub fn warm(&mut self) {
        for weight in Weight::ALL {
            let _ = self.layout("Roblox 0:30 2026-12-01 Ag", 15.0, weight, 1.25, 1.0);
            let _ = self.system.get_font_matches(&beside(weight, &Attrs::new()));
        }
    }

    fn with_db(db: fontdb::Database) -> Self {
        Self {
            system: FontSystem::new_with_locale_and_db("en-US".into(), db),
            swash: SwashCache::new(),
            masks: HashMap::new(),
            chosen: None,
            offered: vec![FAMILY, MONO_FAMILY],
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
        let whole = size * scale;
        let chosen = self.chosen.clone().filter(|_| weight != Weight::Mono);
        let px = whole * chosen.as_ref().map_or(1.0, |c| c.fit);
        let metrics = Metrics::new(px, whole * line);
        let mut attrs = Attrs::new();
        if weight != Weight::Mono {
            attrs = attrs.font_features(tabular());
        }
        if tracking != 0.0 {
            attrs = attrs.letter_spacing(tracking);
        }
        let buffer = self.shape(text, weight, attrs, metrics, chosen.as_deref());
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

    /// `text` shaped in `weight`, the letters its face has not in the system's
    /// nearest: asked for a weight the system's face for their script does not come
    /// in, every face would be read in turn until one had them.
    fn shape(
        &mut self,
        text: &str,
        weight: Weight,
        attrs: Attrs,
        metrics: Metrics,
        chosen: Option<&Chosen>,
    ) -> Buffer {
        let mut buffer = Buffer::new(&mut self.system, metrics);
        buffer.set_size(None, None);
        let (family, css) = chosen.map_or((weight.family(), weight.css()), |c| {
            (c.family, c.weights[weight as usize])
        });
        let attrs = attrs.family(Family::Name(family)).weight(css);
        let parts = match chosen {
            Some(c) => parts(text, |letter| c.has(letter)),
            None => own_parts(text, weight),
        };
        if parts.iter().all(|(_, covered)| *covered) {
            buffer.set_text(text, &attrs, Shaping::Advanced, None);
        } else {
            let other = beside(weight, &attrs);
            let spans = parts.into_iter().map(|(part, covered)| {
                let look = if covered { &attrs } else { &other };
                (part, look.clone())
            });
            buffer.set_rich_text(spans, &attrs, Shaping::Advanced, None);
        }
        buffer.shape_until_scroll(&mut self.system, false);
        buffer
    }

    /// A glyph's coverage mask, rasterized once and kept.
    pub fn mask(&mut self, key: CacheKey) -> Option<Arc<GlyphMask>> {
        if let Some(mask) = self.masks.get(&key) {
            return mask.clone();
        }
        let mask = self.draw(key).map(Arc::new);
        self.masks.insert(key, mask.clone());
        mask
    }

    /// A color glyph (an emoji) in one ink: the line drawing its font has beside the
    /// colored one. `None` when it has none.
    fn line_drawing(&mut self, key: CacheKey) -> Option<GlyphMask> {
        use tiny_skia::{FillRule, Mask, PathBuilder, Transform};
        let lines = self
            .swash
            .get_outline_commands_uncached(&mut self.system, key)?;
        let (dx, dy) = (key.x_bin.as_float(), key.y_bin.as_float());
        let at = |x: f32, y: f32| (x + dx, -(y + dy));
        let mut path = PathBuilder::new();
        for line in &lines {
            match line {
                Command::MoveTo(p) => {
                    let (x, y) = at(p.x, p.y);
                    path.move_to(x, y);
                }
                Command::LineTo(p) => {
                    let (x, y) = at(p.x, p.y);
                    path.line_to(x, y);
                }
                Command::QuadTo(c, p) => {
                    let ((cx, cy), (x, y)) = (at(c.x, c.y), at(p.x, p.y));
                    path.quad_to(cx, cy, x, y);
                }
                Command::CurveTo(a, b, p) => {
                    let ((ax, ay), (bx, by), (x, y)) = (at(a.x, a.y), at(b.x, b.y), at(p.x, p.y));
                    path.cubic_to(ax, ay, bx, by, x, y);
                }
                Command::Close => path.close(),
            }
        }
        let path = path.finish()?;
        let r = path.bounds();
        let (left, top) = (r.left().floor(), r.top().floor());
        let (width, height) = (r.right().ceil() - left, r.bottom().ceil() - top);
        let mut mask = Mask::new(width as u32, height as u32)?;
        let place = Transform::from_translate(-left, -top);
        mask.fill_path(&path, FillRule::Winding, true, place);
        Some(GlyphMask {
            left: left as i32,
            top: -top as i32,
            width: mask.width(),
            height: mask.height(),
            alpha: mask.take(),
        })
    }

    /// A glyph's coverage mask, drawn anew.
    fn draw(&mut self, key: CacheKey) -> Option<GlyphMask> {
        let image = self.swash.get_image_uncached(&mut self.system, key)?;
        if image.content == SwashContent::Color
            && let Some(drawing) = self.line_drawing(key)
        {
            return Some(drawing);
        }
        let (width, height) = (image.placement.width, image.placement.height);
        let pixels = |alpha: fn(&[u8; 4]) -> u8| {
            let (pixels, _) = image.data.as_chunks::<4>();
            pixels.iter().map(alpha).collect()
        };
        let alpha = match image.content {
            SwashContent::Mask => image.data,
            // A color glyph with no line drawing: its shape.
            SwashContent::Color => pixels(|p| p[3]),
            SwashContent::SubpixelMask => pixels(|p| p[0].max(p[1]).max(p[2])),
        };
        (alpha.len() == (width * height) as usize).then_some(GlyphMask {
            left: image.placement.left,
            top: image.placement.top,
            width,
            height,
            alpha,
        })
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
        let metrics = Metrics::new(px, px * CAPTION_LINE);
        // Always in Glint's own: what is in a clip does not change with a setting.
        let buffer = self.shape(&caption.words, weight, Attrs::new(), metrics, None);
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
        // Kept for these words alone: letters this tall are drawn once at their size.
        let mut letters = HashMap::new();
        for (key, x, y, line) in glyphs {
            let mask = letters.entry(key).or_insert_with(|| self.draw(key));
            let Some(mask) = mask else {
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

/// `attrs` for letters `weight`'s own face has not.
fn beside<'a>(weight: Weight, attrs: &Attrs<'a>) -> Attrs<'a> {
    let attrs = attrs.clone().family(Family::Name(FAMILY));
    attrs.weight(weight.beside())
}

/// The system's fonts for what the embedded faces have not: other scripts, emoji and
/// symbols, as Windows ships them. Any of a PC's hundreds more would only be read in
/// vain for a letter none of them has.
const SYSTEM: &[&str] = &[
    "Cambria Math",
    "Ebrima",
    "Gadugi",
    "Javanese Text",
    "Leelawadee UI",
    "MV Boli",
    "Malgun Gothic",
    "Microsoft Himalaya",
    "Microsoft JhengHei UI",
    "Microsoft New Tai Lue",
    "Microsoft PhagsPa",
    "Microsoft Tai Le",
    "Microsoft YaHei UI",
    "Microsoft Yi Baiti",
    "Mongolian Baiti",
    "Myanmar Text",
    "Nirmala UI",
    "Segoe UI",
    "Segoe UI Emoji",
    "Segoe UI Historic",
    "Segoe UI Symbol",
    "SimSun-ExtB",
    "Yu Gothic",
];

/// The upright faces of `family` in `db`, at their usual width.
fn upright<'a>(
    db: &'a fontdb::Database,
    family: &'a str,
) -> impl Iterator<Item = &'a fontdb::FaceInfo> {
    db.faces().filter(move |f| {
        f.style == fontdb::Style::Normal
            && f.stretch == fontdb::Stretch::Normal
            && f.families.iter().any(|(name, _)| name == family)
    })
}

/// Leaves in `db` the embedded faces, `family`, and of [`SYSTEM`] the weights asked
/// for ([`Weight::beside`]).
fn keep_fallbacks(db: &mut fontdb::Database, family: &str) {
    let kept = |face: &fontdb::FaceInfo| {
        let mut families = face.families.iter();
        matches!(face.source, fontdb::Source::Binary(_))
            || face.families.iter().any(|(name, _)| name == family)
            || Weight::ALL.iter().any(|w| w.beside() == face.weight)
                && families.any(|(name, _)| SYSTEM.contains(&name.as_str()))
    };
    let others: Vec<fontdb::ID> = db.faces().filter(|f| !kept(f)).map(|f| f.id).collect();
    for id in others {
        db.remove_face(id);
    }
}

/// Whether `c` belongs to the letter before it: a mark, a joiner, a skin tone.
fn joins(c: char) -> bool {
    matches!(
        c,
        '\u{300}'..='\u{36f}'
            | '\u{200c}'
            | JOINER
            | '\u{20d0}'..='\u{20ff}'
            | '\u{fe00}'..='\u{fe0f}'
            | '\u{1f3fb}'..='\u{1f3ff}'
            | '\u{e0020}'..='\u{e007f}'
    )
}

/// What joins two emoji into one.
const JOINER: char = '\u{200d}';

/// [`parts`] by `weight`'s embedded face.
fn own_parts(text: &str, weight: Weight) -> Vec<(&str, bool)> {
    match ttf_parser::Face::parse(weight.face(), 0) {
        Ok(face) => parts(text, |c| face.glyph_index(c).is_some()),
        Err(_) => vec![(text, true)],
    }
}

/// `text` in runs of letters the face has, as `has` says, or has not (`false`); a
/// letter is never parted from what joins it. Every face has all of ASCII.
fn parts(text: &str, has: impl Fn(char) -> bool) -> Vec<(&str, bool)> {
    if text.is_ascii() {
        return vec![(text, true)];
    }
    // Each letter with what joins it: where it starts, and whether the face has it.
    let mut letters: Vec<(usize, bool)> = Vec::new();
    let mut joined = false;
    for (at, c) in text.char_indices() {
        // What only shapes the letter before it need not be in the face.
        let shapes = c.is_control() || matches!(c, '\u{200c}'..=JOINER | '\u{fe00}'..='\u{fe0f}');
        let has = shapes || has(c);
        match letters.last_mut() {
            Some((_, all)) if joined || joins(c) => *all &= has,
            _ => letters.push((at, has)),
        }
        joined = c == JOINER;
    }
    let mut out = Vec::new();
    let mut from = 0;
    for next in letters.windows(2).filter(|pair| pair[0].1 != pair[1].1) {
        out.push((&text[from..next[1].0], next[0].1));
        from = next[1].0;
    }
    if let Some((_, has)) = letters.last() {
        out.push((&text[from..], *has));
    }
    out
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

    /// Words in another family: in its own letters, no wider than in Glint's, a
    /// letter it has not from beside it, and a clip's words as they always were.
    #[test]
    fn a_chosen_family_sets_the_words_and_fits_where_glint_s_own_did() {
        let words = "Quality 1080p \u{2605} Settings";
        let mut own = Fonts::embedded();
        let mut fonts = Fonts::embedded();
        fonts.choose(MONO_FAMILY);
        assert_eq!(fonts.family(), MONO_FAMILY);
        let lay = |f: &mut Fonts, text: &str, w| f.layout(text, 14.0, w, 1.25, 1.0);
        for weight in Weight::ALL {
            let (a, b) = (lay(&mut own, words, weight), lay(&mut fonts, words, weight));
            assert_eq!(a.height, b.height);
            assert_eq!(a.glyphs == b.glyphs, weight == Weight::Mono, "{weight:?}");
        }
        for text in ["Settings", "Keyframe interval", "After a game", "0:30"] {
            let (a, b) = (own.width_of(text), fonts.width_of(text));
            assert!(b <= a * 1.12, "{text}: {b} past {a}");
        }
        let title = Caption::title("Ace");
        assert_eq!(own.caption(&title, 64), fonts.caption(&title, 64));
        // Glint's own again, and for a family that is not here or not offered.
        for name in [FAMILY, "", "Wingdings", "OpenDyslexic"] {
            fonts.choose(name);
            assert_eq!(fonts.family(), FAMILY, "{name}");
            assert_eq!(
                lay(&mut own, words, Weight::Regular),
                lay(&mut fonts, words, Weight::Regular)
            );
        }
    }

    #[test]
    fn a_face_s_letters_are_told_from_those_it_has_not() {
        let face = ttf_parser::Face::parse(REGULAR, 0).expect("a face");
        let chosen = Chosen {
            family: FAMILY,
            weights: Weight::ALL.map(Weight::css),
            letters: letters(&face),
            fit: 1.0,
        };
        for c in [
            'A',
            'z',
            '0',
            '\u{e9}',
            '\u{416}',
            '\u{4e00}',
            '\u{1f600}',
            '\u{0}',
        ] {
            assert_eq!(chosen.has(c), face.glyph_index(c).is_some(), "{c:?}");
        }
    }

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

    /// A caption's letters are each as tall as its source and drawn once at that
    /// size: kept, a text resized by hand held 80 MB of them.
    #[test]
    fn a_caption_s_letters_are_not_kept() {
        let mut fonts = Fonts::embedded();
        let run = fonts.layout("Glint", 15.0, Weight::Regular, 1.25, 1.0);
        let _ = fonts.mask(run.glyphs[0].key);
        for height in 50..100 {
            fonts.caption(&caption("Good game"), height).expect("drawn");
        }
        assert_eq!(fonts.masks.len(), 1, "the interface's own");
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

    /// Inter Regular as another family and weight, with the letters of `has` alone: a
    /// system font, made up.
    fn face_with(family: &str, weight: u16, has: std::ops::RangeInclusive<char>) -> Vec<u8> {
        let be32 = |at: usize| u32::from_be_bytes(REGULAR[at..at + 4].try_into().expect("4"));
        let (first, last) = (u32::from(*has.start()), u32::from(*has.end()));
        // Every letter is the same glyph (format 13).
        let mut cmap = [0u16, 1, 3, 10].map(u16::to_be_bytes).concat();
        cmap.extend(12u32.to_be_bytes());
        cmap.extend([13u16, 0].map(u16::to_be_bytes).concat());
        cmap.extend([28, 0, 1, first, last, 20].map(u32::to_be_bytes).concat());
        let word: Vec<u8> = family.encode_utf16().flat_map(u16::to_be_bytes).collect();
        let len = word.len() as u16;
        let mut name = [0u16, 2, 30].map(u16::to_be_bytes).concat();
        for id in [1u16, 6] {
            name.extend([3, 1, 0x409, id, len, 0].map(u16::to_be_bytes).concat());
        }
        name.extend(word);
        let count = usize::from(u16::from_be_bytes([REGULAR[4], REGULAR[5]]));
        let mut head = REGULAR[..12].to_vec();
        let mut body = Vec::new();
        for record in (0..count).map(|i| 12 + 16 * i) {
            let tag = &REGULAR[record..record + 4];
            let (at, len) = (be32(record + 8) as usize, be32(record + 12) as usize);
            let mut table = match tag {
                b"cmap" => cmap.clone(),
                b"name" => name.clone(),
                _ => REGULAR[at..at + len].to_vec(),
            };
            if tag == b"OS/2" {
                table[4..6].copy_from_slice(&weight.to_be_bytes());
            }
            head.extend_from_slice(tag);
            head.extend(0u32.to_be_bytes());
            head.extend(((12 + 16 * count + body.len()) as u32).to_be_bytes());
            head.extend((table.len() as u32).to_be_bytes());
            body.extend(table);
            body.resize(body.len().next_multiple_of(4), 0);
        }
        head.extend(body);
        head
    }

    /// The embedded faces, then `faces` as files in `dir`.
    fn system(dir: &std::path::Path, faces: &[(&str, u16, char, char)]) -> fontdb::Database {
        let mut db = embedded_db();
        for (i, (family, weight, first, last)) in faces.iter().enumerate() {
            let file = dir.join(format!("{i}.ttf"));
            std::fs::write(&file, face_with(family, *weight, *first..=*last)).expect("written");
            db.load_font_file(&file).expect("a font");
        }
        db
    }

    /// The faces read from disk so far.
    fn read(fonts: &Fonts) -> Vec<(&str, u16)> {
        let faces = fonts.system.db().faces();
        faces
            .filter(|f| matches!(f.source, fontdb::Source::SharedFile(..)))
            .map(|f| (f.families[0].0.as_str(), f.weight.0))
            .collect()
    }

    /// A title is semibold, and Windows' faces for other scripts are regular or
    /// bold: the bold one for its script is read, not every face in turn.
    #[cfg(windows)]
    #[test]
    fn a_title_in_another_script_reads_that_script_s_face_alone() {
        let dir = tempfile::tempdir().expect("a folder");
        let mut faces = Vec::new();
        for weight in [400, 700] {
            faces.extend([
                ("Ebrima", weight, '\u{1200}', '\u{137f}'),
                ("Nirmala UI", weight, '\u{900}', '\u{97f}'),
                ("Malgun Gothic", weight, '\u{ac00}', '\u{d7a3}'),
            ]);
        }
        let mut fonts = Fonts::with_db(system(dir.path(), &faces));
        let run = fonts.layout("롤 5인큐", 15.0, Weight::SemiBold, 1.25, 1.0);
        assert_eq!(read(&fonts), [("Malgun Gothic", 700)]);
        assert!(run.glyphs.iter().all(|g| g.key.glyph_id != 0), "{run:?}");
        // The figure in it stays in the title's own face.
        let five = fonts.layout("5", 15.0, Weight::SemiBold, 1.25, 1.0);
        let glyph = |g: &PlacedGlyph| (g.key.font_id, g.key.glyph_id);
        let own = glyph(&five.glyphs[0]);
        assert!(run.glyphs.iter().any(|g| glyph(g) == own), "{run:?}");
        // Plain text is as plain in it.
        fonts.layout("롤", 15.0, Weight::Regular, 1.25, 1.0);
        assert_eq!(
            read(&fonts),
            [("Malgun Gothic", 400), ("Malgun Gothic", 700)]
        );
    }

    /// A letter no face has (an emoji newer than the PC's) is looked for in the
    /// fallbacks alone, not in every font installed.
    #[test]
    fn a_letter_no_face_has_reads_the_fallbacks_alone() {
        let dir = tempfile::tempdir().expect("a folder");
        let faces = [
            ("Comic Things", 700, 'a', 'z'),
            ("Ebrima", 700, '\u{1200}', '\u{137f}'),
            ("Ebrima", 300, '\u{1200}', '\u{137f}'),
            ("Party Letters", 400, 'a', 'z'),
        ];
        let mut db = system(dir.path(), &faces);
        keep_fallbacks(&mut db, "Calibri");
        let mut fonts = Fonts::with_db(db);
        fonts.warm();
        fonts.layout("Win \u{1fae9}", 15.0, Weight::SemiBold, 1.25, 1.0);
        assert_eq!(read(&fonts), [("Ebrima", 700)]);
    }

    #[test]
    fn every_weight_is_warmed_and_drawn_in_its_own_face() {
        // A weight added is added to the list too.
        let place = |weight: Weight| match weight {
            Weight::Regular => 0,
            Weight::Medium => 1,
            Weight::SemiBold => 2,
            Weight::Light => 3,
            Weight::Mono => 4,
        };
        for (i, weight) in Weight::ALL.into_iter().enumerate() {
            assert_eq!(place(weight), i);
        }
        let mut fonts = Fonts::embedded();
        for weight in Weight::ALL {
            let run = fonts.layout("A", 15.0, weight, 1.25, 1.0);
            let face = ttf_parser::Face::parse(weight.face(), 0).expect("a face");
            let drawn = fonts.system.db().face(run.glyphs[0].key.font_id);
            let named = &drawn.expect("a face").post_script_name;
            let mut names = face.names().into_iter();
            assert!(
                names.any(|n| n.to_string().as_ref() == Some(named)),
                "{named}"
            );
        }
    }

    #[test]
    fn a_letter_keeps_what_joins_it() {
        let family = "\u{1f468}\u{200d}\u{1f469}\u{200d}\u{1f467}";
        let semi = Weight::SemiBold;
        assert_eq!(own_parts("Clutch 1v5", semi), [("Clutch 1v5", true)]);
        assert_eq!(own_parts("Café 1v5", semi), [("Café 1v5", true)]);
        assert_eq!(
            own_parts(&format!("us {family} 1\u{fe0f}\u{20e3}!"), semi),
            [
                ("us ", true),
                (family, false),
                (" ", true),
                ("1\u{fe0f}\u{20e3}", false),
                ("!", true)
            ]
        );
        assert_eq!(own_parts("e\u{301}", semi), [("e\u{301}", true)]);
        assert_eq!(own_parts("", semi), [("", true)]);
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

    /// An emoji is drawn in the text's one ink, as its font's line drawing of it:
    /// filled in, every face was the same disc.
    #[cfg(windows)]
    #[test]
    fn two_faces_are_told_apart() {
        let mut fonts = Fonts::with_system(FAMILY);
        let mut drawn = |face: &str| {
            let run = fonts.layout(face, 20.0, Weight::Regular, 1.25, 1.0);
            let glyph = run.glyphs.first().expect("a glyph").key;
            fonts.mask(glyph).expect("drawn")
        };
        let (glad, angry) = (drawn("\u{1f600}"), drawn("\u{1f621}"));
        assert_ne!(glad.alpha, angry.alpha);
        for face in [glad, angry] {
            let ink: usize = face.alpha.iter().map(|a| usize::from(*a)).sum();
            let share = ink as f64 / (255 * face.alpha.len()) as f64;
            assert!((0.1..0.6).contains(&share), "{share}: lines, not a disc");
        }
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
