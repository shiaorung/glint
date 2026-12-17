//! A small, real H.264 encoder for tests and the self-test.
//!
//! Constrained Baseline, CAVLC. Keyframes are IDR pictures made only of `I_PCM`
//! macroblocks (raw samples, lossless). Other frames are P pictures where each
//! macroblock that changed since the previous frame is `I_PCM` and every other one is
//! `P_Skip` (copied from the previous frame). Every decoder plays the result, so a
//! clip from the synthetic pipeline can be checked with a normal player.
//!
//! BT.709's matrix in the stream's color range, with its transfer and range signalled
//! in the VUI, matching the hardware encoders.
//!
//! [`SoftwareDecoder`] reads those streams back (and nothing else), so export
//! can be tested end to end on any OS.

use std::collections::VecDeque;
use std::sync::Arc;

use glint_core::clock::Timestamp;
use glint_core::media::{Bgra, Codec, Color, ColorRange, Packet, RateControl, StreamInfo};
use glint_mux::bits::{BitReader, BitWriter};
use glint_mux::nal::{from_rbsp, join_annex_b, to_rbsp};

use crate::{EncodeError, Encoder, Settings};

const MB: usize = 16;
/// `log2_max_frame_num_minus4 = 4`: frame numbers wrap at 256.
const FRAME_NUM_BITS: u32 = 8;

/// YUV 4:2:0, padded to whole macroblocks.
#[derive(Clone, PartialEq, Eq)]
struct Yuv {
    y: Vec<u8>,
    u: Vec<u8>,
    v: Vec<u8>,
    stride: usize,
}

/// The software encoder. Accepts [`Bgra`] frames of exactly the configured size.
pub struct SoftwareH264 {
    settings: Settings,
    mbs: (usize, usize),
    previous: Option<Yuv>,
    frame_num: u32,
    idr_id: u32,
    out: VecDeque<Packet>,
}

impl SoftwareH264 {
    /// Opens the encoder. Only H.264 is supported; rate control is ignored because
    /// every coded macroblock is lossless.
    pub fn new(settings: Settings) -> Result<Self, EncodeError> {
        if settings.codec != Codec::H264 {
            return Err(EncodeError::Unsupported(format!(
                "software encoder writes H.264, not {}",
                settings.codec.name()
            )));
        }
        if settings.width < 16 || settings.height < 16 || settings.width % 2 == 1 {
            return Err(EncodeError::Unsupported(format!(
                "size {}x{}",
                settings.width, settings.height
            )));
        }
        let mbs = (
            (settings.width as usize).div_ceil(MB),
            (settings.height as usize).div_ceil(MB),
        );
        Ok(Self {
            settings: Settings {
                rate_control: RateControl::Cqp,
                qp: 0,
                ..settings
            },
            mbs,
            previous: None,
            frame_num: 0,
            idr_id: 0,
            out: VecDeque::new(),
        })
    }

    /// BGRA to BT.709 4:2:0 in the stream's range, fixed point (16.16). Padding
    /// repeats the edge pixels. The width is even, so each chroma sample inside the
    /// picture averages two whole columns; past its edge, the last column twice.
    fn convert(&self, image: &Bgra) -> Yuv {
        let (mbw, mbh) = self.mbs;
        let stride = mbw * MB;
        let rows = mbh * MB;
        let (w, h) = (image.width as usize, image.height as usize);
        let src: &[u8] = &image.data;
        let mut y = vec![0u8; stride * rows];
        let half = stride / 2;
        let mut u = vec![0u8; half * rows / 2];
        let mut v = vec![0u8; half * rows / 2];
        let color = self.settings.color;
        let [ky, kb, kr] = fixed(color.to_yuv());
        let (lo, hi) = chroma_span(color);
        let row = |k: [i32; 4], [r, g, b]: [i32; 3]| (k[0] * r + k[1] * g + k[2] * b + k[3]) >> 16;
        let rgb = |p: &[u8; 4]| [i32::from(p[2]), i32::from(p[1]), i32::from(p[0])];
        let line = |row: usize| {
            let row = row.min(h - 1);
            &src[row * w * 4..(row + 1) * w * 4]
        };
        for (r, out) in y.chunks_exact_mut(stride).enumerate() {
            let (inside, pad) = out.split_at_mut(w);
            for (o, p) in inside.iter_mut().zip(line(r).as_chunks::<4>().0) {
                *o = row(ky, rgb(p)).clamp(0, 255) as u8;
            }
            pad.fill(inside[w - 1]);
        }
        // Four pixels' mean, rounded, then its two chroma samples.
        let chroma = |a: &[u8; 4], b: &[u8; 4], c: &[u8; 4], d: &[u8; 4]| {
            let [a, b, c, d] = [rgb(a), rgb(b), rgb(c), rgb(d)];
            let mean: [i32; 3] = std::array::from_fn(|i| (a[i] + b[i] + c[i] + d[i] + 2) / 4);
            (
                row(kb, mean).clamp(lo, hi) as u8,
                row(kr, mean).clamp(lo, hi) as u8,
            )
        };
        let planes = u.chunks_exact_mut(half).zip(v.chunks_exact_mut(half));
        for (r, (us, vs)) in planes.enumerate() {
            let (top, bottom) = (line(r * 2), line(r * 2 + 1));
            let (top, bottom) = (top.as_chunks::<4>().0, bottom.as_chunks::<4>().0);
            let pairs = top.as_chunks::<2>().0.iter().zip(bottom.as_chunks::<2>().0);
            for ((uo, vo), ([a, b], [c, d])) in us.iter_mut().zip(vs.iter_mut()).zip(pairs) {
                (*uo, *vo) = chroma(a, b, c, d);
            }
            let (t, b) = (&top[w - 1], &bottom[w - 1]);
            let (pu, pv) = chroma(t, t, b, b);
            us[w / 2..].fill(pu);
            vs[w / 2..].fill(pv);
        }
        Yuv { y, u, v, stride }
    }

    fn sps(&self) -> Vec<u8> {
        let s = &self.settings;
        let (mbw, mbh) = self.mbs;
        let mut w = BitWriter::new();
        w.bits(66, 8); // profile_idc: Baseline
        w.bits(0xc0, 8); // constraint_set0 and set1: Constrained Baseline
        w.bits(40, 8); // level 4.0
        w.ue(0); // seq_parameter_set_id
        w.ue(FRAME_NUM_BITS - 4); // log2_max_frame_num_minus4
        w.ue(2); // pic_order_cnt_type 2: output order is decode order
        w.ue(1); // max_num_ref_frames
        w.bit(false); // gaps_in_frame_num_value_allowed_flag
        w.ue(mbw as u32 - 1);
        w.ue(mbh as u32 - 1);
        w.bit(true); // frame_mbs_only_flag
        w.bit(true); // direct_8x8_inference_flag
        let crop_right = (mbw * MB - s.width as usize) / 2;
        let crop_bottom = (mbh * MB - s.height as usize) / 2;
        let crop = crop_right > 0 || crop_bottom > 0;
        w.bit(crop);
        if crop {
            w.ue(0);
            w.ue(crop_right as u32);
            w.ue(0);
            w.ue(crop_bottom as u32);
        }
        w.bit(true); // vui_parameters_present_flag
        w.bit(false); // aspect_ratio_info_present_flag
        w.bit(false); // overscan_info_present_flag
        w.bit(true); // video_signal_type_present_flag
        let (primaries, transfer, matrix, full) = s.color.codes();
        w.bits(5, 3); // video_format: unspecified
        w.bit(full); // video_full_range_flag
        w.bit(true); // colour_description_present_flag
        w.bits(u64::from(primaries), 8); // BT.709 primaries
        w.bits(u64::from(transfer), 8); // BT.709 or sRGB transfer
        w.bits(u64::from(matrix), 8); // BT.709 matrix
        w.bit(false); // chroma_loc_info_present_flag
        w.bit(true); // timing_info_present_flag
        w.bits(1, 32); // num_units_in_tick
        w.bits(u64::from(s.fps) * 2, 32); // time_scale: two ticks per frame
        w.bit(false); // fixed_frame_rate_flag: frames may repeat or drop
        w.bit(false); // nal_hrd_parameters_present_flag
        w.bit(false); // vcl_hrd_parameters_present_flag
        w.bit(false); // pic_struct_present_flag
        w.bit(true); // bitstream_restriction_flag
        w.bit(true); // motion_vectors_over_pic_boundaries_flag
        w.ue(0); // max_bytes_per_pic_denom
        w.ue(0); // max_bits_per_mb_denom
        w.ue(16); // log2_max_mv_length_horizontal
        w.ue(16); // log2_max_mv_length_vertical
        w.ue(0); // max_num_reorder_frames: display at once
        w.ue(1); // max_dec_frame_buffering
        w.trailing_bits();
        nal(0x67, &w.finish())
    }

    fn pps() -> Vec<u8> {
        let mut w = BitWriter::new();
        w.ue(0); // pic_parameter_set_id
        w.ue(0); // seq_parameter_set_id
        w.bit(false); // entropy_coding_mode_flag: CAVLC
        w.bit(false); // bottom_field_pic_order_in_frame_present_flag
        w.ue(0); // num_slice_groups_minus1
        w.ue(0); // num_ref_idx_l0_default_active_minus1
        w.ue(0); // num_ref_idx_l1_default_active_minus1
        w.bit(false); // weighted_pred_flag
        w.bits(0, 2); // weighted_bipred_idc
        w.se(0); // pic_init_qp_minus26
        w.se(0); // pic_init_qs_minus26
        w.se(0); // chroma_qp_index_offset
        w.bit(true); // deblocking_filter_control_present_flag
        w.bit(false); // constrained_intra_pred_flag
        w.bit(false); // redundant_pic_cnt_present_flag
        w.trailing_bits();
        nal(0x68, &w.finish())
    }

    fn slice(&self, yuv: &Yuv, idr: bool, changed: &[bool]) -> Vec<u8> {
        let mut w = BitWriter::new();
        w.ue(0); // first_mb_in_slice
        w.ue(if idr { 7 } else { 5 }); // slice_type: I or P, same for the whole picture
        w.ue(0); // pic_parameter_set_id
        w.bits(u64::from(self.frame_num), FRAME_NUM_BITS);
        if idr {
            w.ue(self.idr_id);
        } else {
            w.bit(false); // num_ref_idx_active_override_flag
            w.bit(false); // ref_pic_list_modification_flag_l0
        }
        // dec_ref_pic_marking()
        if idr {
            w.bit(false); // no_output_of_prior_pics_flag
            w.bit(false); // long_term_reference_flag
        } else {
            w.bit(false); // adaptive_ref_pic_marking_mode_flag: sliding window
        }
        w.se(0); // slice_qp_delta
        w.ue(1); // disable_deblocking_filter_idc: off, PCM is exact

        let (mbw, _) = self.mbs;
        let mut skipped = 0u32;
        for (index, &code) in changed.iter().enumerate() {
            if !code {
                skipped += 1;
                continue;
            }
            if !idr {
                w.ue(skipped); // mb_skip_run
                skipped = 0;
            }
            w.ue(if idr { 25 } else { 30 }); // mb_type I_PCM (offset by 5 in P slices)
            w.align_zero(); // pcm_alignment_zero_bit
            let (mx, my) = (index % mbw, index / mbw);
            let s = yuv.stride;
            for row in 0..MB {
                let at = (my * MB + row) * s + mx * MB;
                w.bytes(&yuv.y[at..at + MB]);
            }
            for plane in [&yuv.u, &yuv.v] {
                for row in 0..MB / 2 {
                    let at = (my * MB / 2 + row) * s / 2 + mx * MB / 2;
                    w.bytes(&plane[at..at + MB / 2]);
                }
            }
        }
        if skipped > 0 {
            w.ue(skipped);
        }
        w.trailing_bits();
        nal(if idr { 0x65 } else { 0x41 }, &w.finish())
    }

    /// Which macroblocks differ from the previous frame: each row of each plane
    /// marks the ones it differs in.
    fn changed(&self, yuv: &Yuv, previous: &Yuv) -> Vec<bool> {
        let mut changed = vec![false; self.mbs.0 * self.mbs.1];
        let s = yuv.stride;
        mark::<MB>(&mut changed, &yuv.y, &previous.y, s);
        mark::<{ MB / 2 }>(&mut changed, &yuv.u, &previous.u, s / 2);
        mark::<{ MB / 2 }>(&mut changed, &yuv.v, &previous.v, s / 2);
        changed
    }
}

/// Marks in `changed` (a flag per macroblock, row by row) each one whose `N` by `N`
/// block of a plane `width` wide differs between `now` and `before`.
fn mark<const N: usize>(changed: &mut [bool], now: &[u8], before: &[u8], width: usize) {
    let mbw = width / N;
    let rows = now.chunks_exact(width).zip(before.chunks_exact(width));
    for (r, (a, b)) in rows.enumerate() {
        let blocks = a.as_chunks::<N>().0.iter().zip(b.as_chunks::<N>().0);
        for (flag, (a, b)) in changed[r / N * mbw..][..mbw].iter_mut().zip(blocks) {
            *flag |= a != b;
        }
    }
}

/// A NAL unit: header byte, then the payload with emulation prevention.
fn nal(header: u8, rbsp: &[u8]) -> Vec<u8> {
    let mut out = vec![header];
    out.extend(from_rbsp(rbsp));
    out
}

impl Encoder for SoftwareH264 {
    type Image = Bgra;

    fn stream(&self) -> StreamInfo {
        self.settings.stream()
    }

    fn backend(&self) -> String {
        "software".to_owned()
    }

    fn settings(&self) -> Settings {
        self.settings
    }

    fn encode(&mut self, image: &Bgra, time: Timestamp, keyframe: bool) -> Result<(), EncodeError> {
        let want = (self.settings.width, self.settings.height);
        if (image.width, image.height) != want {
            return Err(EncodeError::Size {
                got: (image.width, image.height),
                want,
            });
        }
        let yuv = self.convert(image);
        let idr = keyframe || self.previous.is_none();
        let data = if idr {
            self.frame_num = 0;
            self.idr_id = (self.idr_id + 1) % 2;
            let all = vec![true; self.mbs.0 * self.mbs.1];
            let slice = self.slice(&yuv, true, &all);
            join_annex_b([self.sps().as_slice(), &Self::pps(), &slice])
        } else {
            self.frame_num = (self.frame_num + 1) % (1 << FRAME_NUM_BITS);
            let changed = match &self.previous {
                Some(previous) => self.changed(&yuv, previous),
                None => vec![true; self.mbs.0 * self.mbs.1],
            };
            join_annex_b([self.slice(&yuv, false, &changed).as_slice()])
        };
        self.previous = Some(yuv);
        self.out.push_back(Packet {
            time,
            keyframe: idr,
            data: Arc::from(data),
        });
        Ok(())
    }

    fn receive(&mut self) -> Result<Option<Packet>, EncodeError> {
        Ok(self.out.pop_front())
    }

    fn flush(&mut self) -> Result<Vec<Packet>, EncodeError> {
        Ok(self.out.drain(..).collect())
    }
}

/// Why a picture could not be decoded.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
#[error("software decode: {0}")]
pub struct DecodeError(pub &'static str);

impl From<glint_mux::bits::BitsError> for DecodeError {
    fn from(_: glint_mux::bits::BitsError) -> Self {
        DecodeError("the slice ends early")
    }
}

/// Decodes what [`SoftwareH264`] writes, and nothing else: IDR pictures of
/// `I_PCM` macroblocks, P pictures of `I_PCM` and `P_Skip` ones. The picture size
/// comes from the container, so parameter sets are passed over.
pub struct SoftwareDecoder {
    width: u32,
    height: u32,
    mbs: (usize, usize),
    picture: Option<Yuv>,
    color: Color,
}

impl SoftwareDecoder {
    /// A decoder for `width` by `height` pictures.
    pub fn new(width: u32, height: u32) -> Self {
        Self {
            width,
            height,
            mbs: (
                (width as usize).div_ceil(MB),
                (height as usize).div_ceil(MB),
            ),
            picture: None,
            color: Color::default(),
        }
    }

    /// Reads pictures coded in `color` (the file's `colr`), not Glint's default.
    #[must_use]
    pub fn with_color(mut self, color: Color) -> Self {
        self.color = color;
        self
    }

    /// Decodes one access unit, given as its NAL units (no start codes or length
    /// prefixes). Returns its picture, or `None` if it had no slice.
    pub fn decode<'a>(
        &mut self,
        nals: impl IntoIterator<Item = &'a [u8]>,
    ) -> Result<Option<Bgra>, DecodeError> {
        let mut decoded = false;
        for nal in nals {
            let Some(&header) = nal.first() else {
                continue;
            };
            let idr = match header & 0x1f {
                5 => true,
                1 => false,
                _ => continue,
            };
            self.slice(&to_rbsp(&nal[1..]), idr)?;
            decoded = true;
        }
        Ok(decoded.then(|| self.bgra()))
    }

    fn slice(&mut self, rbsp: &[u8], idr: bool) -> Result<(), DecodeError> {
        let (mbw, mbh) = self.mbs;
        let mut picture = match (&self.picture, idr) {
            (_, true) => Yuv {
                y: vec![16; mbw * MB * mbh * MB],
                u: vec![128; mbw * MB / 2 * mbh * MB / 2],
                v: vec![128; mbw * MB / 2 * mbh * MB / 2],
                stride: mbw * MB,
            },
            (Some(previous), false) => previous.clone(),
            (None, false) => return Err(DecodeError("a P picture before any IDR")),
        };
        let mut r = BitReader::new(rbsp);
        if r.ue()? != 0 {
            return Err(DecodeError("more than one slice"));
        }
        let _slice_type = r.ue()?;
        let _pps = r.ue()?;
        let _frame_num = r.bits(FRAME_NUM_BITS)?;
        if idr {
            let _idr_id = r.ue()?;
            r.skip(2)?; // no_output_of_prior_pics, long_term_reference
        } else {
            if r.bit()? || r.bit()? {
                return Err(DecodeError("reference list changes"));
            }
            if r.bit()? {
                return Err(DecodeError("adaptive reference marking"));
            }
        }
        let _qp_delta = r.se()?;
        if r.ue()? != 1 {
            return Err(DecodeError("deblocking"));
        }
        let total = mbw * mbh;
        let mut index = 0;
        while index < total {
            if !idr {
                index += r.ue()? as usize; // P_Skip: the previous picture stays
                if index >= total {
                    break;
                }
            }
            let pcm = if idr { 25 } else { 30 };
            if r.ue()? != pcm {
                return Err(DecodeError("a macroblock other than I_PCM"));
            }
            let pad = (8 - r.position() % 8) % 8;
            r.skip(pad)?;
            let at = r.position() / 8;
            let bytes = rbsp
                .get(at..at + MB * MB * 3 / 2)
                .ok_or(DecodeError("a macroblock ends early"))?;
            r.skip(MB * MB * 3 / 2 * 8)?;
            let (mx, my) = (index % mbw, index / mbw);
            let s = picture.stride;
            let (luma, chroma) = bytes.split_at(MB * MB);
            for row in 0..MB {
                let to = (my * MB + row) * s + mx * MB;
                picture.y[to..to + MB].copy_from_slice(&luma[row * MB..(row + 1) * MB]);
            }
            for (plane, data) in [&mut picture.u, &mut picture.v]
                .into_iter()
                .zip(chroma.chunks(MB * MB / 4))
            {
                for row in 0..MB / 2 {
                    let to = (my * MB / 2 + row) * s / 2 + mx * MB / 2;
                    plane[to..to + MB / 2].copy_from_slice(&data[row * MB / 2..(row + 1) * MB / 2]);
                }
            }
            index += 1;
        }
        self.picture = Some(picture);
        Ok(())
    }

    /// The current picture as BGRA: BT.709 in its range back to RGB, chroma shared
    /// by each 2x2 block.
    fn bgra(&self) -> Bgra {
        let (w, h) = (self.width as usize, self.height as usize);
        let mut data = vec![255u8; w * h * 4];
        let [kr, kg, kb] = fixed(self.color.to_rgb());
        if let Some(p) = &self.picture {
            let s = p.stride;
            for y in 0..h {
                for x in 0..w {
                    let l = i32::from(p.y[y * s + x]);
                    let c = (y / 2) * s / 2 + x / 2;
                    let (cb, cr) = (i32::from(p.u[c]), i32::from(p.v[c]));
                    let row = |k: [i32; 4]| (k[0] * l + k[1] * cb + k[2] * cr + k[3]) >> 16;
                    let (r, g, b) = (row(kr), row(kg), row(kb));
                    let at = (y * w + x) * 4;
                    data[at] = b.clamp(0, 255) as u8;
                    data[at + 1] = g.clamp(0, 255) as u8;
                    data[at + 2] = r.clamp(0, 255) as u8;
                }
            }
        }
        Bgra {
            width: self.width,
            height: self.height,
            data: Arc::from(data),
        }
    }
}

/// A color matrix (weights, then an offset over 255) in 16.16 fixed point for byte
/// values, rounding included in the offset.
fn fixed(m: [[f32; 4]; 3]) -> [[i32; 4]; 3] {
    m.map(|row| {
        let w = |v: f32| (v * 65_536.0).round() as i32;
        [w(row[0]), w(row[1]), w(row[2]), w(row[3] * 255.0) + 32_768]
    })
}

/// The chroma code values a range allows.
fn chroma_span(color: Color) -> (i32, i32) {
    match color.range {
        ColorRange::Limited => (16, 240),
        ColorRange::Full => (0, 255),
    }
}

#[cfg(test)]
mod tests {
    use super::SoftwareH264;
    use crate::{Encoder, Settings};
    use glint_core::clock::Timestamp;
    use glint_core::media::{Bgra, Codec, RateControl};
    use glint_mux::nal::{nal_type, split_annex_b};
    use std::sync::Arc;

    fn settings(width: u32, height: u32) -> Settings {
        Settings {
            codec: Codec::H264,
            rate_control: RateControl::Cbr,
            bitrate: 0,
            peak: 0,
            depth: None,
            color: glint_core::media::Color::default(),
            qp: 0,
            fps: 30,
            gop_frames: 30,
            width,
            height,
        }
    }

    fn frame(width: u32, height: u32, square_x: u32) -> Bgra {
        let mut data = vec![40u8; (width * height * 4) as usize];
        for y in 0..16.min(height) {
            for x in square_x..(square_x + 16).min(width) {
                let i = ((y * width + x) * 4) as usize;
                data[i..i + 4].copy_from_slice(&[20, 200, 240, 255]);
            }
        }
        Bgra {
            width,
            height,
            data: Arc::from(data),
        }
    }

    #[test]
    fn keyframes_carry_parameter_sets_and_deltas_are_small() {
        let mut enc = SoftwareH264::new(settings(64, 48)).unwrap();
        enc.encode(&frame(64, 48, 0), Timestamp::ZERO, true)
            .unwrap();
        enc.encode(&frame(64, 48, 0), Timestamp::from_nanos(1), false)
            .unwrap();
        enc.encode(&frame(64, 48, 16), Timestamp::from_nanos(2), false)
            .unwrap();
        let packets = enc.flush().unwrap();
        assert_eq!(packets.len(), 3);
        let types: Vec<u8> = split_annex_b(&packets[0].data)
            .iter()
            .map(|n| nal_type(Codec::H264, n))
            .collect();
        assert_eq!(types, [7, 8, 5]);
        assert!(packets[0].keyframe && !packets[1].keyframe);
        // 12 macroblocks of 384 PCM bytes each in the keyframe.
        assert!(packets[0].data.len() > 12 * 384);
        // Unchanged: one skip run. Moved square: two macroblocks.
        assert!(packets[1].data.len() < 16, "{}", packets[1].data.len());
        let moved = packets[2].data.len();
        assert!((2 * 384..3 * 384).contains(&moved), "{moved}");
    }

    #[test]
    fn same_input_gives_the_same_stream() {
        let run = || {
            let mut enc = SoftwareH264::new(settings(48, 32)).unwrap();
            for i in 0..5 {
                enc.encode(
                    &frame(48, 32, i * 8),
                    Timestamp::from_nanos(u64::from(i)),
                    i == 0,
                )
                .unwrap();
            }
            enc.flush().unwrap()
        };
        assert_eq!(run(), run());
    }

    #[test]
    fn refuses_other_codecs_and_wrong_sizes() {
        let mut hevc = settings(64, 48);
        hevc.codec = Codec::Hevc;
        assert!(SoftwareH264::new(hevc).is_err());
        let mut enc = SoftwareH264::new(settings(64, 48)).unwrap();
        assert!(
            enc.encode(&frame(32, 32, 0), Timestamp::ZERO, true)
                .is_err()
        );
    }

    /// full range is coded on 0 to 255, declared in the VUI, and read
    /// back to the same colors; read as limited it would come back too contrasty.
    #[test]
    fn full_range_is_coded_declared_and_read_back() {
        use super::SoftwareDecoder;
        use glint_core::media::{Color, ColorRange, ColorSpace};
        use glint_mux::nal::split_annex_b;
        let (w, h) = (32, 32);
        let gray = |v: u8| Bgra {
            width: w,
            height: h,
            data: Arc::from([v, v, v, 255].repeat((w * h) as usize)),
        };
        let full = Color {
            space: ColorSpace::Srgb,
            range: ColorRange::Full,
        };
        let mut enc = SoftwareH264::new(Settings {
            color: full,
            ..settings(w, h)
        })
        .unwrap();
        let picture = gray(40);
        enc.encode(&picture, Timestamp::from_nanos(0), true)
            .unwrap();
        let packet = enc.flush().unwrap().remove(0);
        let units = split_annex_b(&packet.data);
        // The SPS's VUI: video_full_range_flag set, sRGB transfer (13).
        let sps = super::to_rbsp(units.iter().find(|u| u[0] & 0x1f == 7).expect("an SPS"));
        // As bits: video_format 5, the full-range flag, colour description present,
        // then primaries 1, transfer 13, matrix 1, eight bits each.
        let bits: String = sps.iter().map(|b| format!("{b:08b}")).collect();
        let signal = "10111000000010000110100000001";
        assert!(bits.contains(signal), "{bits}");
        let limited = SoftwareH264::new(settings(w, h)).unwrap().sps();
        let limited: String = super::to_rbsp(&limited)
            .iter()
            .map(|b| format!("{b:08b}"))
            .collect();
        assert!(
            limited.contains("10101000000010000000100000001"),
            "{limited}"
        );
        let mut dec = SoftwareDecoder::new(w, h).with_color(full);
        let got = dec.decode(units.iter().copied()).unwrap().unwrap();
        assert!(
            got.pixel(8, 8)[0].abs_diff(40) <= 1,
            "{:?}",
            got.pixel(8, 8)
        );
        let mut wrong = SoftwareDecoder::new(w, h);
        let off = wrong.decode(units.iter().copied()).unwrap().unwrap();
        assert!(off.pixel(8, 8)[0] < 30, "{:?}", off.pixel(8, 8));
    }

    #[test]
    fn the_decoder_reads_back_what_the_encoder_wrote() {
        use super::SoftwareDecoder;
        use glint_mux::nal::split_annex_b;
        let (w, h) = (72, 40); // not whole macroblocks, to check the cropping
        let mut enc = SoftwareH264::new(settings(w, h)).unwrap();
        let frames: Vec<Bgra> = (0..6).map(|i| frame(w, h, i * 8)).collect();
        for (i, f) in frames.iter().enumerate() {
            enc.encode(f, Timestamp::from_nanos(i as u64), i % 3 == 0)
                .unwrap();
        }
        let packets = enc.flush().unwrap();
        let mut dec = SoftwareDecoder::new(w, h);
        for (packet, want) in packets.iter().zip(&frames) {
            let got = dec.decode(split_annex_b(&packet.data)).unwrap().unwrap();
            assert_eq!((got.width, got.height), (w, h));
            // Flat colours survive 4:2:0 and back within a step or two; an edge
            // between them blurs by a chroma sample.
            for (y, x) in [(2, 2), (30, 60), (8, 40)] {
                let (a, b) = (got.pixel(x, y), want.pixel(x, y));
                for c in 0..3 {
                    assert!(a[c].abs_diff(b[c]) <= 2, "({x},{y}) {a:?} vs {b:?}");
                }
            }
        }
        // Without an IDR first, a P picture cannot decode.
        let mut fresh = SoftwareDecoder::new(w, h);
        assert!(fresh.decode(split_annex_b(&packets[1].data)).is_err());
        assert_eq!(fresh.decode([&[0x67u8, 1, 2][..]]).unwrap(), None);
    }
}
