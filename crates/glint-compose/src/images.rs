//! Image sources: a still picture, or an animated one (GIF, WebP, APNG) that
//! plays its own frame delays on a loop. Decoding works on bytes (the shell reads
//! the file); choosing the frame for a moment is pure. A slideshow's pictures are
//! fitted into one canvas and faded one into the next here too.

use std::io::Cursor;
use std::sync::Arc;
use std::time::Duration;

use glint_core::media::Bgra;
use image::{AnimationDecoder, ImageFormat};

/// Largest side kept; bigger images are scaled down on load (a scene shows them at
/// most frame-sized, and every frame is held in memory).
pub const MAX_SIDE: u32 = 2048;
/// Shortest frame delay honored; browsers treat less as this too.
pub const MIN_DELAY: Duration = Duration::from_millis(20);
/// Most frames kept from an animation.
pub const MAX_FRAMES: usize = 600;
/// Most bytes an animation's frames take, all held decoded beside the game. A full
/// screen of 1080p is 32 frames of it, a second at 30 fps: a longer one is held smaller.
pub const MAX_HELD: usize = 256 << 20;

/// A decoded image: one frame, or many with their delays.
#[derive(Clone, Debug)]
pub struct Animation {
    /// Frames and how long each shows.
    pub frames: Vec<(Bgra, Duration)>,
}

/// Why an image could not be used.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum ImageError {
    /// Not an image this build reads.
    #[error("image: {0}")]
    Decode(String),
}

fn bgra(rgba: &image::RgbaImage) -> Bgra {
    let (w, h) = rgba.dimensions();
    let data: Vec<u8> = rgba
        .as_raw()
        .as_chunks::<4>()
        .0
        .iter()
        .flat_map(|p| [p[2], p[1], p[0], p[3]])
        .collect();
    Bgra {
        width: w,
        height: h,
        data: Arc::from(data),
    }
}

/// `size` scaled down (never up) to at most `side` on its longer one.
fn within((w, h): (u32, u32), side: u32) -> (u32, u32) {
    let scale = (f64::from(side) / f64::from(w.max(h))).min(1.0);
    let scaled = |v: u32| ((f64::from(v) * scale).round() as u32).max(1);
    (scaled(w), scaled(h))
}

fn fitted(rgba: image::RgbaImage, side: u32) -> image::RgbaImage {
    let size = rgba.dimensions();
    let (w, h) = within(size, side);
    if (w, h) == size {
        return rgba;
    }
    image::imageops::resize(&rgba, w, h, image::imageops::FilterType::Triangle)
}

/// The longest side at which `count` frames of `size` take at most `most` bytes.
fn side_for(size: (u32, u32), count: usize, most: usize) -> u32 {
    let bytes = |side: u32| {
        let (w, h) = within(size, side);
        w as usize * h as usize * 4 * count
    };
    let mut side = size.0.max(size.1);
    let over = bytes(side) as f64 / most.max(1) as f64;
    if over > 1.0 {
        side = (f64::from(side) / over.sqrt()).ceil() as u32;
    }
    while side > 1 && bytes(side) > most {
        side -= 1;
    }
    side
}

/// The frames of the animation `open` starts from its first, all of one size and
/// within `most` bytes together.
fn frames<'a, D: AnimationDecoder<'a>>(
    open: impl Fn() -> Result<D, ImageError>,
    most: usize,
) -> Result<Vec<(Bgra, Duration)>, ImageError> {
    let read = |frame: Result<image::Frame, image::ImageError>, side| {
        let frame = frame.map_err(|e| ImageError::Decode(e.to_string()))?;
        let delay = Duration::from(frame.delay()).max(MIN_DELAY);
        Ok((bgra(&fitted(frame.into_buffer(), side)), delay))
    };
    let mut out: Vec<(Bgra, Duration)> = Vec::new();
    let mut held = 0;
    let mut coming = open()?.into_frames().take(MAX_FRAMES);
    while let Some(frame) = coming.next() {
        let (picture, delay) = read(frame, MAX_SIDE)?;
        held += picture.data.len();
        if held > most {
            // Too many at this size: counted to the end, then read again smaller.
            let count = out.len() + 1 + coming.count();
            out = Vec::with_capacity(count);
            let side = side_for((picture.width, picture.height), count, most);
            for frame in open()?.into_frames().take(MAX_FRAMES) {
                out.push(read(frame, side)?);
            }
            return Ok(out);
        }
        out.push((picture, delay));
    }
    Ok(out)
}

impl Animation {
    /// Decodes PNG (and APNG), JPEG, GIF or WebP from `bytes`.
    pub fn decode(bytes: &[u8]) -> Result<Self, ImageError> {
        Self::decode_within(bytes, MAX_HELD)
    }

    /// As [`Animation::decode`], an animation's frames within `most` bytes together.
    fn decode_within(bytes: &[u8], most: usize) -> Result<Self, ImageError> {
        let fail = |e: image::ImageError| ImageError::Decode(e.to_string());
        let format = image::guess_format(bytes).map_err(fail)?;
        #[expect(
            clippy::wildcard_enum_match_arm,
            reason = "every other format is a still, and the list is open"
        )]
        let animated = match format {
            ImageFormat::Gif => {
                let open = || image::codecs::gif::GifDecoder::new(Cursor::new(bytes)).map_err(fail);
                frames(open, most)?
            }
            ImageFormat::WebP => {
                let open =
                    || image::codecs::webp::WebPDecoder::new(Cursor::new(bytes)).map_err(fail);
                if open()?.has_animation() {
                    frames(open, most)?
                } else {
                    Vec::new()
                }
            }
            ImageFormat::Png => {
                let open = || image::codecs::png::PngDecoder::new(Cursor::new(bytes)).map_err(fail);
                if open()?.is_apng().map_err(fail)? {
                    frames(|| open()?.apng().map_err(fail), most)?
                } else {
                    Vec::new()
                }
            }
            _ => Vec::new(),
        };
        if !animated.is_empty() {
            return Ok(Self { frames: animated });
        }
        let still = image::load_from_memory(bytes).map_err(fail)?.to_rgba8();
        Ok(Self {
            frames: vec![(bgra(&fitted(still, MAX_SIDE)), Duration::ZERO)],
        })
    }

    /// Whether it has more than one frame.
    pub fn animated(&self) -> bool {
        self.frames.len() > 1
    }

    /// The frame shown `elapsed` after it started, looping.
    pub fn index_at(&self, elapsed: Duration) -> usize {
        if !self.animated() {
            return 0;
        }
        let total: Duration = self.frames.iter().map(|(_, d)| *d).sum();
        if total.is_zero() {
            return 0;
        }
        let mut at =
            Duration::from_nanos(u64::try_from(elapsed.as_nanos() % total.as_nanos()).unwrap_or(0));
        for (i, (_, delay)) in self.frames.iter().enumerate() {
            if at < *delay {
                return i;
            }
            at -= *delay;
        }
        self.frames.len() - 1
    }

    /// How long from `elapsed` until the frame changes; `None` for a still.
    pub fn until_next(&self, elapsed: Duration) -> Option<Duration> {
        if !self.animated() {
            return None;
        }
        let total: Duration = self.frames.iter().map(|(_, d)| *d).sum();
        let mut at = Duration::from_nanos(
            u64::try_from(elapsed.as_nanos() % total.as_nanos().max(1)).unwrap_or(0),
        );
        for (_, delay) in &self.frames {
            if at < *delay {
                return Some(*delay - at);
            }
            at -= *delay;
        }
        Some(Duration::ZERO)
    }
}

/// The first frame of a picture in `bytes`, at most [`MAX_SIDE`] on its longer
/// side: a slide shows one frame, so an animation's others are never decoded.
pub fn still(bytes: &[u8]) -> Result<Bgra, ImageError> {
    let picture = image::load_from_memory(bytes)
        .map_err(|e| ImageError::Decode(e.to_string()))?
        .to_rgba8();
    Ok(bgra(&fitted(picture, MAX_SIDE)))
}

/// A slideshow's canvas: its first picture's shape, scaled down (never up) to fit
/// inside `bound`, the frame it is drawn into.
pub fn canvas_for(first: (u32, u32), bound: (u32, u32)) -> (u32, u32) {
    let (w, h) = (f64::from(first.0.max(1)), f64::from(first.1.max(1)));
    let scale = (f64::from(bound.0.max(1)) / w)
        .min(f64::from(bound.1.max(1)) / h)
        .min(1.0);
    (
        ((w * scale).round() as u32).max(1),
        ((h * scale).round() as u32).max(1),
    )
}

/// `picture` as large as fits inside a `canvas`-sized frame, centered; the rest
/// clear.
pub fn fit_into(picture: &Bgra, canvas: (u32, u32)) -> Bgra {
    let (cw, ch) = (canvas.0.max(1), canvas.1.max(1));
    let (pw, ph) = (picture.width.max(1), picture.height.max(1));
    let scale = (f64::from(cw) / f64::from(pw)).min(f64::from(ch) / f64::from(ph));
    let w = ((f64::from(pw) * scale).round() as u32).clamp(1, cw);
    let h = ((f64::from(ph) * scale).round() as u32).clamp(1, ch);
    // Every channel is filtered alike, so BGRA resizes as RGBA does.
    let sized = if (w, h) == (picture.width, picture.height) {
        picture.data.to_vec()
    } else {
        match image::RgbaImage::from_raw(picture.width, picture.height, picture.data.to_vec()) {
            Some(raw) => image::imageops::resize(&raw, w, h, image::imageops::FilterType::Triangle)
                .into_raw(),
            None => vec![0; (w * h * 4) as usize],
        }
    };
    if (w, h) == (cw, ch) {
        return Bgra {
            width: cw,
            height: ch,
            data: Arc::from(sized),
        };
    }
    let mut data = vec![0u8; (cw * ch * 4) as usize];
    let (x0, y0) = ((cw - w) / 2, (ch - h) / 2);
    for (row, line) in sized.chunks_exact((w * 4) as usize).enumerate() {
        let at = (((y0 + row as u32) * cw + x0) * 4) as usize;
        data[at..at + line.len()].copy_from_slice(line);
    }
    Bgra {
        width: cw,
        height: ch,
        data: Arc::from(data),
    }
}

/// Each sRGB byte in linear light, on 16 bits.
fn linear_lut() -> &'static [u16; 256] {
    static LUT: std::sync::OnceLock<[u16; 256]> = std::sync::OnceLock::new();
    LUT.get_or_init(|| {
        std::array::from_fn(|i| {
            (glint_core::srgb::decode(i as f64 / 255.0) * 65535.0).round() as u16
        })
    })
}

/// Linear light on 16 bits, each step as its sRGB byte: fine enough that a step near
/// black is a twentieth of a level.
fn srgb_lut() -> &'static [u8] {
    static LUT: std::sync::OnceLock<Vec<u8>> = std::sync::OnceLock::new();
    LUT.get_or_init(|| {
        (0..=u16::MAX)
            .map(|v| (glint_core::srgb::encode(f64::from(v) / 65535.0) * 255.0).round() as u8)
            .collect()
    })
}

/// `from` faded `t` (0 to 1) of the way into `to`, the same size: a cross-fade of
/// light, mixed in linear light as the Studio canvas mixes a slide over
/// the next, so two pictures never pass through a dim, muddy middle;
/// weighted by each one's cover, so a clear edge never darkens what fades over it.
pub fn cross_fade(from: &Bgra, to: &Bgra, t: f32) -> Bgra {
    let weight = (t.clamp(0.0, 1.0) * 256.0).round() as u32;
    if weight == 0 || (from.width, from.height) != (to.width, to.height) {
        return if weight < 128 {
            from.clone()
        } else {
            to.clone()
        };
    }
    if weight == 256 {
        return to.clone();
    }
    let (linear, srgb) = (linear_lut(), srgb_lut());
    let mut data = vec![0u8; from.data.len()];
    for ((out, a), b) in data
        .as_chunks_mut::<4>()
        .0
        .iter_mut()
        .zip(from.data.as_chunks::<4>().0)
        .zip(to.data.as_chunks::<4>().0)
    {
        let pa = u64::from(a[3]) * u64::from(256 - weight);
        let pb = u64::from(b[3]) * u64::from(weight);
        let total = pa + pb;
        if total == 0 {
            continue;
        }
        for c in 0..3 {
            let light = u64::from(linear[usize::from(a[c])]) * pa
                + u64::from(linear[usize::from(b[c])]) * pb;
            out[c] = srgb[((light + total / 2) / total) as usize];
        }
        out[3] = ((total + 128) / 256) as u8;
    }
    Bgra {
        width: from.width,
        height: from.height,
        data: Arc::from(data),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::codecs::gif::GifEncoder;
    use image::{Delay, Frame, Rgba, RgbaImage};

    fn png(w: u32, h: u32) -> Vec<u8> {
        let img = RgbaImage::from_pixel(w, h, Rgba([10, 20, 30, 255]));
        let mut out = Cursor::new(Vec::new());
        img.write_to(&mut out, ImageFormat::Png).expect("encodes");
        out.into_inner()
    }

    fn gif(delays_ms: &[u32]) -> Vec<u8> {
        gif_of((4, 3), delays_ms)
    }

    fn gif_of((w, h): (u32, u32), delays_ms: &[u32]) -> Vec<u8> {
        let mut out = Vec::new();
        {
            let mut encoder = GifEncoder::new(&mut out);
            for (i, ms) in delays_ms.iter().enumerate() {
                let shade = (i as u8).wrapping_mul(60);
                let img = RgbaImage::from_pixel(w, h, Rgba([shade, 0, 0, 255]));
                let frame = Frame::from_parts(img, 0, 0, Delay::from_numer_denom_ms(*ms, 1));
                encoder.encode_frame(frame).expect("frame");
            }
        }
        out
    }

    fn solid(w: u32, h: u32, px: [u8; 4]) -> Bgra {
        Bgra {
            width: w,
            height: h,
            data: Arc::from(px.repeat((w * h) as usize)),
        }
    }

    #[test]
    fn a_slide_is_one_frame_fitted_into_the_first_s_shape_and_faded_into_the_next() {
        // A GIF's first frame only.
        let first = still(&gif(&[100, 50])).expect("decodes");
        assert_eq!((first.width, first.height), (4, 3));
        assert_eq!(first.data[2], 0, "the first frame's red");
        // The canvas: the first picture's shape, never larger than the frame.
        assert_eq!(canvas_for((4000, 3000), (1920, 1080)), (1440, 1080));
        assert_eq!(canvas_for((800, 600), (1920, 1080)), (800, 600));
        // A tall picture in a wide canvas: as tall as it, centered, clear beside.
        let tall = fit_into(&solid(2, 4, [9, 9, 9, 255]), (8, 4));
        assert_eq!((tall.width, tall.height), (8, 4));
        assert_eq!(tall.pixel(0, 0), [0, 0, 0, 0]);
        assert_eq!(tall.pixel(4, 2), [9, 9, 9, 255]);
        assert_eq!(tall.pixel(7, 3), [0, 0, 0, 0]);
        let same = fit_into(&solid(8, 4, [1, 2, 3, 255]), (8, 4));
        assert_eq!(same.pixel(7, 3), [1, 2, 3, 255]);
        // Halfway: half the light of each, so black into white passes
        // through 188, not a dim 128; a clear side takes the other's color, half seen.
        let black = solid(2, 1, [0, 0, 0, 255]);
        let white = solid(2, 1, [255, 255, 255, 255]);
        let half = cross_fade(&black, &white, 0.5);
        assert_eq!(half.pixel(0, 0), [188, 188, 188, 255]);
        // Red into green: each at half its light, never the muddy olive of 128s.
        let red = solid(2, 1, [0, 0, 255, 255]);
        let green = solid(2, 1, [0, 255, 0, 255]);
        assert_eq!(
            cross_fade(&red, &green, 0.5).pixel(0, 0),
            [0, 188, 188, 255]
        );
        // Every step of a fade between two colors is a mix of their light.
        let (from, to) = ([40u8, 90, 200], [220u8, 160, 30]);
        let a = solid(1, 1, [from[0], from[1], from[2], 255]);
        let b = solid(1, 1, [to[0], to[1], to[2], 255]);
        for step in 0..=16 {
            let t = step as f32 / 16.0;
            let got = cross_fade(&a, &b, t).pixel(0, 0);
            let w = (f64::from(t) * 256.0).round() / 256.0;
            for c in 0..3 {
                let light = (1.0 - w) * glint_core::srgb::decode(f64::from(from[c]) / 255.0)
                    + w * glint_core::srgb::decode(f64::from(to[c]) / 255.0);
                let want = glint_core::srgb::encode(light) * 255.0;
                assert!(
                    (f64::from(got[c]) - want).abs() <= 0.6,
                    "{t} {c}: {got:?} {want}"
                );
            }
        }
        let clear = solid(2, 1, [0, 0, 0, 0]);
        let into = cross_fade(&clear, &white, 0.5);
        assert_eq!(into.pixel(1, 0), [255, 255, 255, 128]);
        assert_eq!(cross_fade(&black, &white, 0.0).pixel(0, 0), [0, 0, 0, 255]);
        assert_eq!(cross_fade(&black, &white, 1.0).pixel(0, 0), [255; 4]);
    }

    #[test]
    fn a_png_is_one_frame_in_bgra() {
        let a = Animation::decode(&png(3, 2)).expect("decodes");
        assert!(!a.animated());
        let (frame, _) = &a.frames[0];
        assert_eq!((frame.width, frame.height), (3, 2));
        assert_eq!(&frame.data[..4], &[30, 20, 10, 255]);
        assert_eq!(a.index_at(Duration::from_secs(9)), 0);
        assert_eq!(a.until_next(Duration::ZERO), None);
    }

    #[test]
    fn a_gif_plays_its_delays_on_a_loop() {
        let a = Animation::decode(&gif(&[100, 50, 200])).expect("decodes");
        assert_eq!(a.frames.len(), 3);
        let ms = Duration::from_millis;
        assert_eq!(a.index_at(ms(0)), 0);
        assert_eq!(a.index_at(ms(99)), 0);
        assert_eq!(a.index_at(ms(100)), 1);
        assert_eq!(a.index_at(ms(149)), 1);
        assert_eq!(a.index_at(ms(150)), 2);
        assert_eq!(a.index_at(ms(350)), 0, "loops after 350 ms");
        assert_eq!(a.until_next(ms(120)), Some(ms(30)));
    }

    /// Every frame is held decoded beside the game, so a long full-screen overlay
    /// would take gigabytes: it is held smaller, and plays as it did.
    #[test]
    fn a_long_animation_is_held_smaller_with_every_frame_and_delay() {
        let delays: Vec<u32> = (0..10).map(|i| 50 + 10 * i).collect();
        let bytes = gif_of((80, 60), &delays);
        let held = |a: &Animation| a.frames.iter().map(|(f, _)| f.data.len()).sum::<usize>();
        let whole = Animation::decode(&bytes).expect("decodes");
        assert_eq!(held(&whole), 80 * 60 * 4 * 10, "within the limit: as it is");
        let most = held(&whole) / 5;
        let small = Animation::decode_within(&bytes, most).expect("decodes");
        assert!(held(&small) <= most, "{} of {most}", held(&small));
        assert!(held(&small) > most * 9 / 10, "no smaller than it must be");
        assert_eq!(small.frames.len(), 10);
        for ((a, was), (b, now)) in whole.frames.iter().zip(&small.frames) {
            assert_eq!(was, now);
            assert_eq!((b.width, b.height), (35, 26), "its shape kept");
            assert_eq!(a.data[..4], b.data[..4], "the same picture");
        }
        // A strip whose short side rounds up still fits.
        assert!(side_for((2000, 3), 600, 1 << 20) >= 1);
        let (w, h) = within((2000, 3), side_for((2000, 3), 600, 1 << 20));
        assert!(w as usize * h as usize * 4 * 600 <= 1 << 20);
    }

    #[test]
    fn big_images_are_scaled_down_and_junk_is_refused() {
        let a = Animation::decode(&png(4096, 1024)).expect("decodes");
        assert_eq!((a.frames[0].0.width, a.frames[0].0.height), (MAX_SIDE, 512));
        assert!(Animation::decode(b"not an image").is_err());
    }
}
