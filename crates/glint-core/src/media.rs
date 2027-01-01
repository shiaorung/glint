//! Encoded media shared by capture, encode, the replay buffer and the muxer.

use std::sync::Arc;
use std::time::Duration;

use serde::{Deserialize, Serialize};

use crate::clock::Timestamp;

/// Video codec.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Codec {
    /// H.264 / AVC.
    H264,
    /// H.265 / HEVC, the default.
    #[default]
    Hevc,
    /// AV1.
    Av1,
}

impl Codec {
    /// Short lowercase name, as written in config and sidecars.
    pub const fn name(self) -> &'static str {
        match self {
            Codec::H264 => "h264",
            Codec::Hevc => "hevc",
            Codec::Av1 => "av1",
        }
    }
}

/// Rate control.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum RateControl {
    /// Constant bitrate: predictable buffer size.
    #[default]
    Cbr,
    /// Variable bitrate under a peak: the max bitrate, else 1.5 times the target.
    Vbr,
    /// Constant quantizer.
    Cqp,
    /// Quality-defined variable bitrate: a quality level held under the
    /// peak, where the encoder offers it.
    Qvbr,
}

/// How a picture's RGB is described. Both are SDR with BT.709
/// primaries and matrix; they differ in the transfer function the file declares.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ColorSpace {
    /// The sRGB transfer function: what a Windows desktop and its games draw in.
    Srgb,
    /// The BT.709 transfer function: what video players assume. What Glint always
    /// declared.
    #[default]
    Rec709,
}

impl ColorSpace {
    /// Every space offered.
    pub const ALL: [ColorSpace; 2] = [ColorSpace::Srgb, ColorSpace::Rec709];
}

/// The span of code values a picture's Y'CbCr uses.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ColorRange {
    /// 16 to 235 for luma, as broadcast video: what every player expects. What Glint
    /// always wrote.
    #[default]
    Limited,
    /// 0 to 255: a little more precision, for players that honor it.
    Full,
}

impl ColorRange {
    /// Every range offered.
    pub const ALL: [ColorRange; 2] = [ColorRange::Limited, ColorRange::Full];
}

/// A video stream's color: its space and range.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct Color {
    /// The transfer function declared.
    pub space: ColorSpace,
    /// The code values used.
    pub range: ColorRange,
}

/// BT.709's luma weights for red and blue (green is what is left).
const KR: f32 = 0.2126;
const KB: f32 = 0.0722;

impl Color {
    /// The codes the bitstream's VUI and the file's `colr nclx` box declare
    /// (ISO/IEC 23091-2): colour primaries, transfer characteristics, matrix
    /// coefficients, and the full-range flag.
    pub fn codes(self) -> (u16, u16, u16, bool) {
        let transfer = match self.space {
            ColorSpace::Srgb => 13,
            ColorSpace::Rec709 => 1,
        };
        (1, transfer, 1, self.range == ColorRange::Full)
    }

    /// The color a file's `colr nclx` codes declare, where they are ones Glint
    /// writes; a file without them is taken as Glint always wrote it.
    pub fn from_codes(codes: Option<(u16, u16, u16, bool)>) -> Self {
        let Some((_, transfer, _, full)) = codes else {
            return Self::default();
        };
        Self {
            space: if transfer == 13 {
                ColorSpace::Srgb
            } else {
                ColorSpace::Rec709
            },
            range: if full {
                ColorRange::Full
            } else {
                ColorRange::Limited
            },
        }
    }

    /// RGB (0 to 1) to Y'CbCr code values over 255 (0 to 1): each row is the
    /// weights of R, G and B and then the offset, for Y', Cb and Cr. BT.709's
    /// matrix; limited range puts luma on 16 to 235 and chroma on 16 to 240 about
    /// 128, full range on 0 to 255 about 128.
    pub fn to_yuv(self) -> [[f32; 4]; 3] {
        let kg = 1.0 - KR - KB;
        let (luma, chroma, black) = match self.range {
            ColorRange::Limited => (219.0 / 255.0, 224.0 / 255.0, 16.0 / 255.0),
            ColorRange::Full => (1.0, 1.0, 0.0),
        };
        let middle = 128.0 / 255.0;
        let cb = [-KR / (2.0 * (1.0 - KB)), -kg / (2.0 * (1.0 - KB)), 0.5];
        let cr = [0.5, -kg / (2.0 * (1.0 - KR)), -KB / (2.0 * (1.0 - KR))];
        [
            [KR * luma, kg * luma, KB * luma, black],
            [cb[0] * chroma, cb[1] * chroma, cb[2] * chroma, middle],
            [cr[0] * chroma, cr[1] * chroma, cr[2] * chroma, middle],
        ]
    }

    /// Y'CbCr code values over 255 back to RGB (0 to 1): each row is the weights
    /// of Y', Cb and Cr and then the offset, for R, G and B. The inverse of
    /// [`Color::to_yuv`].
    pub fn to_rgb(self) -> [[f32; 4]; 3] {
        let kg = 1.0 - KR - KB;
        let (luma, chroma, black) = match self.range {
            ColorRange::Limited => (255.0 / 219.0, 255.0 / 224.0, 16.0 / 255.0),
            ColorRange::Full => (1.0, 1.0, 0.0),
        };
        let middle = 128.0 / 255.0;
        // R = Y' + 2(1-Kr) Pr; B = Y' + 2(1-Kb) Pb; G from the luma sum.
        let r_pr = 2.0 * (1.0 - KR) * chroma;
        let b_pb = 2.0 * (1.0 - KB) * chroma;
        let g_pb = -KB / kg * b_pb;
        let g_pr = -KR / kg * r_pr;
        let row = |pb: f32, pr: f32| [luma, pb, pr, -luma * black - (pb + pr) * middle];
        [row(0.0, r_pr), row(g_pb, g_pr), row(b_pb, 0.0)]
    }
}

/// What a decoder needs to know about a video stream before its first packet.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct StreamInfo {
    /// Codec.
    pub codec: Codec,
    /// Coded width in pixels (even).
    pub width: u32,
    /// Coded height in pixels (even).
    pub height: u32,
    /// Nominal frames per second.
    pub fps: u32,
    /// How its pictures' color is coded. A change starts a new stream, as
    /// its parameter sets change.
    pub color: Color,
}

impl StreamInfo {
    /// Nominal duration of one frame.
    pub fn frame_duration(&self) -> Duration {
        Duration::from_nanos(1_000_000_000 / u64::from(self.fps.max(1)))
    }
}

/// Audio codec.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum AudioCodec {
    /// AAC-LC through Media Foundation: what clips carry.
    #[default]
    Aac,
    /// 16-bit little-endian PCM in 1024-frame packets: the software test codec, so
    /// sync can be checked sample-exactly on any OS. Not offered in the config.
    Pcm,
}

impl AudioCodec {
    /// Short lowercase name, as written in sidecars.
    pub const fn name(self) -> &'static str {
        match self {
            AudioCodec::Aac => "aac",
            AudioCodec::Pcm => "pcm",
        }
    }
}

/// What a decoder needs to know about an audio stream. Every packet holds
/// [`AudioInfo::PACKET_FRAMES`] frames.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AudioInfo {
    /// Codec.
    pub codec: AudioCodec,
    /// Frames per second.
    pub rate: u32,
    /// Channels, interleaved.
    pub channels: u16,
    /// Target bits per second (0 for PCM).
    pub bitrate: u32,
}

impl AudioInfo {
    /// Frames per packet: one AAC frame.
    pub const PACKET_FRAMES: u32 = 1024;

    /// Duration of one packet.
    pub fn packet_duration(&self) -> Duration {
        self.frames(u64::from(Self::PACKET_FRAMES))
    }

    /// Duration of `frames` frames, to the nanosecond.
    pub fn frames(&self, frames: u64) -> Duration {
        let nanos = u128::from(frames) * 1_000_000_000 / u128::from(self.rate.max(1));
        Duration::from_nanos(u64::try_from(nanos).unwrap_or(u64::MAX))
    }
}

/// One encoded picture, in the codec's elementary-stream form: Annex B (start codes)
/// for H.264 and HEVC, low-overhead OBUs for AV1.
///
/// Glint never encodes B-frames, so decode order is presentation order and one
/// timestamp is enough.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Packet {
    /// When the picture was captured, on the service clock.
    pub time: Timestamp,
    /// A random-access point: decoding can start here.
    pub keyframe: bool,
    /// The bitstream. Shared, so snapshots of the buffer copy no video.
    pub data: Arc<[u8]>,
}

/// A frame in CPU memory, 8-bit BGRA, rows packed without padding. Used by the
/// synthetic capture source and the software test encoder.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Bgra {
    /// Width in pixels.
    pub width: u32,
    /// Height in pixels.
    pub height: u32,
    /// `width * height * 4` bytes.
    pub data: Arc<[u8]>,
}

/// The brightest a pixel of a black bar is, once encoded and read back.
const BLACK: u8 = 24;

/// A `size` scaled to fit within `most`, aspect kept, at least a pixel each way. Never
/// scales up.
pub fn fitted(size: (u32, u32), most: (u32, u32)) -> (u32, u32) {
    let (w, h) = (f64::from(size.0.max(1)), f64::from(size.1.max(1)));
    let scale = (f64::from(most.0) / w).min(f64::from(most.1) / h).min(1.0);
    let to = |v: f64| ((v * scale).round() as u32).max(1);
    (to(w), to(h))
}

impl Bgra {
    /// The pixel at `(x, y)` as `[b, g, r, a]`, or black outside the frame.
    pub fn pixel(&self, x: u32, y: u32) -> [u8; 4] {
        if x >= self.width || y >= self.height {
            return [0, 0, 0, 255];
        }
        let i = ((y * self.width + x) * 4) as usize;
        let mut out = [0u8; 4];
        out.copy_from_slice(&self.data[i..i + 4]);
        out
    }

    /// How much of the frame is black bars: the share of its width at each side, and of
    /// its height above and below, the same at both for a picture in the middle. The
    /// row or column where a bar ends holds some of it, so it counts as bar.
    pub fn bars(&self) -> (f64, f64) {
        let (w, h) = (self.width as usize, self.height as usize);
        let lit = |x: usize, y: usize| {
            let at = (y * w + x) * 4;
            self.data[at..at + 3].iter().any(|v| *v > BLACK)
        };
        let column = |x: usize| (0..h).any(|y| lit(x, y));
        let row = |y: usize| (0..w).any(|x| lit(x, y));
        let share = |len: usize, lit: &dyn Fn(usize) -> bool| {
            let bar = (0..len / 2)
                .take_while(|i| !lit(*i) && !lit(len - 1 - i))
                .count();
            match bar {
                0 => 0.0,
                n => ((n + 1) as f64 / len as f64).min(0.5),
            }
        };
        (share(w, &column), share(h, &row))
    }

    /// The frame scaled to fit within `max_w` by `max_h`, aspect kept, each output
    /// pixel the average of the source pixels it covers. Never scales up.
    pub fn fit(&self, max_w: u32, max_h: u32) -> Bgra {
        if self.width == 0 || self.height == 0 {
            return self.clone();
        }
        let (w, h) = fitted((self.width, self.height), (max_w, max_h));
        self.resized(w, h)
    }

    /// The frame scaled to exactly `w` by `h` (at least 1 each), each output pixel
    /// the average of the source pixels it covers.
    pub fn resized(&self, w: u32, h: u32) -> Bgra {
        let (w, h) = (w.max(1), h.max(1));
        if (w, h) == (self.width, self.height) || self.width == 0 || self.height == 0 {
            return self.clone();
        }
        // In two passes, the same sums: each source row across every output
        // column's span, then those rows down every output row's span. A pixel's
        // spans are worked out once, not once per pixel.
        let xs: Vec<(u32, u32)> = (0..w).map(|x| span(x, w, self.width)).collect();
        let row = w as usize * 4;
        let mut across = vec![0u32; self.height as usize * row];
        let source = self.data.chunks_exact(self.width as usize * 4);
        for (line, out) in source.zip(across.chunks_exact_mut(row)) {
            for (&(x0, x1), sum) in xs.iter().zip(out.as_chunks_mut::<4>().0) {
                let covered = &line[x0 as usize * 4..x1 as usize * 4];
                for px in covered.as_chunks::<4>().0 {
                    for (s, v) in sum.iter_mut().zip(px) {
                        *s += u32::from(*v);
                    }
                }
            }
        }
        let mut data = Vec::with_capacity((w * h * 4) as usize);
        let mut sums = vec![0u64; row];
        for y in 0..h {
            let (y0, y1) = span(y, h, self.height);
            sums.fill(0);
            let lines = across.chunks_exact(row).skip(y0 as usize);
            for line in lines.take((y1 - y0) as usize) {
                for (s, v) in sums.iter_mut().zip(line) {
                    *s += u64::from(*v);
                }
            }
            for (&(x0, x1), px) in xs.iter().zip(sums.as_chunks::<4>().0) {
                let n = u64::from((y1 - y0) * (x1 - x0)).max(1);
                data.extend(px.iter().map(|s| ((s + n / 2) / n) as u8));
            }
        }
        Bgra {
            width: w,
            height: h,
            data: Arc::from(data),
        }
    }
}

/// Source pixels `[start, end)` covered by output pixel `i` of `out` across `size`.
fn span(i: u32, out: u32, size: u32) -> (u32, u32) {
    let start = u64::from(i) * u64::from(size) / u64::from(out);
    let end = (u64::from(i + 1) * u64::from(size)).div_ceil(u64::from(out));
    (start as u32, (end as u32).clamp(start as u32 + 1, size))
}

#[cfg(test)]
mod tests {
    use super::Bgra;
    use std::sync::Arc;

    /// A `size` picture, black but for `lit` (left, top, width, height).
    fn lit(size: (u32, u32), lit: (u32, u32, u32, u32)) -> Bgra {
        let (x, y, w, h) = lit;
        let data = (0..size.0 * size.1).flat_map(|i| {
            let (px, py) = (i % size.0, i / size.0);
            let on = (x..x + w).contains(&px) && (y..y + h).contains(&py);
            if on {
                [90, 60, 30, 255]
            } else {
                [16, 16, 16, 255]
            }
        });
        Bgra {
            width: size.0,
            height: size.1,
            data: data.collect::<Vec<u8>>().into(),
        }
    }

    #[test]
    fn bars_are_what_is_black_at_both_sides() {
        let close = |got: (f64, f64), want: (f64, f64)| {
            assert!((got.0 - want.0).abs() < 1e-9, "{got:?}");
            assert!((got.1 - want.1).abs() < 1e-9, "{got:?}");
        };
        close(lit((160, 90), (0, 0, 160, 90)).bars(), (0.0, 0.0));
        // The last of a bar, where the picture's edge may be mixed in, goes with it.
        close(lit((160, 90), (20, 0, 120, 90)).bars(), (21.0 / 160.0, 0.0));
        close(
            lit((160, 120), (0, 15, 160, 90)).bars(),
            (0.0, 16.0 / 120.0),
        );
        // Dark on one side only is the picture's own.
        close(lit((160, 90), (40, 0, 120, 90)).bars(), (0.0, 0.0));
        close(lit((160, 90), (0, 0, 0, 0)).bars(), (0.5, 0.5));
        close(lit((1, 1), (0, 0, 1, 1)).bars(), (0.0, 0.0));
    }

    #[test]
    fn resized_is_the_plain_average_of_what_each_pixel_covers() {
        let (w, h) = (37u32, 23u32);
        let data: Vec<u8> = (0..w * h * 4).map(|i| (i * 31 % 251) as u8).collect();
        let frame = Bgra {
            width: w,
            height: h,
            data: Arc::from(data),
        };
        for (ow, oh) in [(35, 22), (18, 11), (5, 3), (1, 1), (50, 29), (37, 7)] {
            let fast = frame.resized(ow, oh);
            for y in 0..oh {
                let (y0, y1) = super::span(y, oh, h);
                for x in 0..ow {
                    let (x0, x1) = super::span(x, ow, w);
                    let n = u64::from((y1 - y0) * (x1 - x0));
                    for c in 0..4 {
                        let sum: u64 = (y0..y1)
                            .flat_map(|sy| (x0..x1).map(move |sx| (sy, sx)))
                            .map(|(sy, sx)| u64::from(frame.data[((sy * w + sx) * 4 + c) as usize]))
                            .sum();
                        let plain = ((sum + n / 2) / n) as u8;
                        let at = ((y * ow + x) * 4 + c) as usize;
                        assert_eq!(fast.data[at], plain, "{ow}x{oh} at {x},{y}");
                    }
                }
            }
        }
    }

    #[test]
    fn fit_keeps_aspect_and_averages() {
        // 4x2: left half black, right half white.
        let mut data = Vec::new();
        for _ in 0..2 {
            for x in 0..4u8 {
                let v = if x < 2 { 0 } else { 255 };
                data.extend_from_slice(&[v, v, v, 255]);
            }
        }
        let frame = Bgra {
            width: 4,
            height: 2,
            data: Arc::from(data),
        };
        let small = frame.fit(2, 2);
        assert_eq!((small.width, small.height), (2, 1));
        assert_eq!(small.pixel(0, 0), [0, 0, 0, 255]);
        assert_eq!(small.pixel(1, 0), [255, 255, 255, 255]);
        let half = frame.fit(1, 100);
        assert_eq!(half.pixel(0, 0), [128, 128, 128, 255]);
        assert_eq!(frame.fit(100, 100), frame, "never scales up");
    }
}

#[cfg(test)]
mod color_tests {
    use super::{Color, ColorRange, ColorSpace};

    fn apply(m: [[f32; 4]; 3], v: [f32; 3]) -> [f32; 3] {
        m.map(|row| row[0] * v[0] + row[1] * v[1] + row[2] * v[2] + row[3])
    }

    fn bytes(v: [f32; 3]) -> [i32; 3] {
        v.map(|c| (c * 255.0).round() as i32)
    }

    #[test]
    fn black_white_and_the_primaries_land_on_their_code_values() {
        let limited = Color::default();
        assert_eq!(bytes(apply(limited.to_yuv(), [0.0; 3])), [16, 128, 128]);
        assert_eq!(bytes(apply(limited.to_yuv(), [1.0; 3])), [235, 128, 128]);
        // BT.709 limited red: Y 63, Cb 102, Cr 240.
        assert_eq!(
            bytes(apply(limited.to_yuv(), [1.0, 0.0, 0.0])),
            [63, 102, 240]
        );
        // Blue: Y 32, Cb 240, Cr 118.
        assert_eq!(
            bytes(apply(limited.to_yuv(), [0.0, 0.0, 1.0])),
            [32, 240, 118]
        );
        let full = Color {
            range: ColorRange::Full,
            ..Color::default()
        };
        assert_eq!(bytes(apply(full.to_yuv(), [0.0; 3])), [0, 128, 128]);
        assert_eq!(bytes(apply(full.to_yuv(), [1.0; 3])), [255, 128, 128]);
        // Full red: Y 54, Cb 99, Cr 255.5 (clamped by whoever stores it).
        let red = apply(full.to_yuv(), [1.0, 0.0, 0.0]);
        assert_eq!(bytes(red)[..2], [54, 99]);
    }

    #[test]
    fn to_rgb_undoes_to_yuv_in_either_range() {
        for range in ColorRange::ALL {
            let color = Color {
                range,
                ..Color::default()
            };
            for rgb in [
                [0.2, 0.5, 0.9],
                [1.0, 1.0, 1.0],
                [0.0, 0.0, 0.0],
                [0.7, 0.1, 0.3],
            ] {
                let back = apply(color.to_rgb(), apply(color.to_yuv(), rgb));
                for c in 0..3 {
                    assert!(
                        (back[c] - rgb[c]).abs() < 1e-5,
                        "{range:?} {rgb:?}: {back:?}"
                    );
                }
            }
        }
    }

    #[test]
    fn the_codes_name_the_space_and_range_and_read_back() {
        assert_eq!(Color::default().codes(), (1, 1, 1, false));
        let srgb_full = Color {
            space: ColorSpace::Srgb,
            range: ColorRange::Full,
        };
        assert_eq!(srgb_full.codes(), (1, 13, 1, true));
        for space in ColorSpace::ALL {
            for range in ColorRange::ALL {
                let c = Color { space, range };
                assert_eq!(Color::from_codes(Some(c.codes())), c);
            }
        }
        assert_eq!(Color::from_codes(None), Color::default());
    }
}
