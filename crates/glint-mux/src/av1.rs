//! AV1 in MP4 (AV1 Codec ISO Media File Format Binding v1.2.0): OBU framing, the
//! sequence header and the `av1C` record.

use crate::MuxError;
use crate::bits::{BitReader, BitsError, leb128, write_leb128};

/// OBU types used here (AV1 spec section 6.2.2).
pub mod obu_type {
    /// Sequence header.
    pub const SEQUENCE_HEADER: u8 = 1;
    /// Temporal delimiter: not stored in MP4 samples.
    pub const TEMPORAL_DELIMITER: u8 = 2;
    /// Padding: not stored either.
    pub const PADDING: u8 = 15;
}

/// One OBU borrowed from a stream.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Obu<'a> {
    /// `obu_type`.
    pub kind: u8,
    /// Header bytes (1, or 2 with the extension byte), without the size field.
    pub header: &'a [u8],
    /// Payload.
    pub payload: &'a [u8],
}

/// Splits a low-overhead bitstream into OBUs. An OBU without a size field runs to
/// the end of the data.
pub fn split(data: &[u8]) -> Result<Vec<Obu<'_>>, MuxError> {
    let bad = MuxError::Codec("AV1 OBU framing");
    let mut out = Vec::new();
    let mut rest = data;
    while !rest.is_empty() {
        let first = rest[0];
        let kind = (first >> 3) & 0xf;
        let extension = first & 0b100 != 0;
        let has_size = first & 0b10 != 0;
        let header_len = if extension { 2 } else { 1 };
        let header = rest.get(..header_len).ok_or(bad.clone())?;
        let after = &rest[header_len..];
        let (payload, next) = if has_size {
            let (size, used) = leb128(after).map_err(|_| bad.clone())?;
            let size = usize::try_from(size).map_err(|_| bad.clone())?;
            let payload = after.get(used..used + size).ok_or(bad.clone())?;
            (payload, &after[used + size..])
        } else {
            (after, &after[after.len()..])
        };
        out.push(Obu {
            kind,
            header,
            payload,
        });
        rest = next;
    }
    Ok(out)
}

/// Writes an OBU with its size field set.
pub fn write_obu(out: &mut Vec<u8>, obu: &Obu<'_>) {
    out.push(obu.header[0] | 0b10);
    out.extend_from_slice(&obu.header[1..]);
    write_leb128(out, obu.payload.len() as u64);
    out.extend_from_slice(obu.payload);
}

/// A temporal unit as an MP4 sample: no temporal delimiters or padding, every OBU
/// with a size field.
pub fn to_sample(data: &[u8]) -> Result<Vec<u8>, MuxError> {
    let mut out = Vec::with_capacity(data.len());
    for obu in split(data)? {
        if obu.kind != obu_type::TEMPORAL_DELIMITER && obu.kind != obu_type::PADDING {
            write_obu(&mut out, &obu);
        }
    }
    Ok(out)
}

/// The fields of a sequence header that `av1C` repeats.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[expect(
    clippy::struct_excessive_bools,
    reason = "the sequence header's own flags, one field each, as av1C repeats them"
)]
pub struct SequenceInfo {
    /// `seq_profile`.
    pub profile: u8,
    /// `seq_level_idx[0]`.
    pub level: u8,
    /// `seq_tier[0]`.
    pub tier: bool,
    /// `high_bitdepth`.
    pub high_bitdepth: bool,
    /// `twelve_bit`.
    pub twelve_bit: bool,
    /// `mono_chrome`.
    pub monochrome: bool,
    /// `subsampling_x`.
    pub subsampling_x: bool,
    /// `subsampling_y`.
    pub subsampling_y: bool,
    /// `chroma_sample_position`.
    pub chroma_sample_position: u8,
    /// `max_frame_width_minus_1 + 1`.
    pub max_width: u32,
    /// `max_frame_height_minus_1 + 1`.
    pub max_height: u32,
}

/// Parses a sequence header OBU payload (AV1 spec section 5.5).
pub fn parse_sequence_header(payload: &[u8]) -> Result<SequenceInfo, MuxError> {
    read_sequence_header(&mut BitReader::new(payload))
        .map_err(|_| MuxError::Codec("AV1 sequence header truncated"))
}

fn read_sequence_header(r: &mut BitReader<'_>) -> Result<SequenceInfo, BitsError> {
    let mut info = SequenceInfo {
        profile: r.u32(3)? as u8,
        ..SequenceInfo::default()
    };
    r.bit()?; // still_picture
    let reduced = r.bit()?;
    if reduced {
        info.level = r.u32(5)? as u8;
    } else {
        read_operating_points(r, &mut info)?;
    }
    let width_bits = r.u32(4)? + 1;
    let height_bits = r.u32(4)? + 1;
    info.max_width = r.u32(width_bits)? + 1;
    info.max_height = r.u32(height_bits)? + 1;
    let frame_ids = if reduced { false } else { r.bit()? };
    if frame_ids {
        r.skip(4 + 3)?;
    }
    r.skip(3)?; // use_128x128_superblock, enable_filter_intra, enable_intra_edge_filter
    if !reduced {
        r.skip(4)?; // interintra, masked, warped, dual filter
        let order_hint = r.bit()?;
        if order_hint {
            r.skip(2)?; // jnt_comp, ref_frame_mvs
        }
        let force_screen_content_tools = if r.bit()? { 2 } else { r.u32(1)? };
        if force_screen_content_tools > 0 && !r.bit()? {
            r.skip(1)?; // seq_force_integer_mv
        }
        if order_hint {
            r.skip(3)?;
        }
    }
    r.skip(3)?; // superres, cdef, restoration
    read_color_config(r, &mut info)?;
    Ok(info)
}

/// The timing and operating-point fields of a full sequence header: the first
/// operating point's level and tier are kept.
fn read_operating_points(r: &mut BitReader<'_>, info: &mut SequenceInfo) -> Result<(), BitsError> {
    let timing_info_present = r.bit()?;
    let mut decoder_model_info_present = false;
    let mut buffer_delay_length = 0;
    if timing_info_present {
        r.skip(64)?; // num_units_in_display_tick, time_scale
        if r.bit()? {
            r.uvlc()?; // num_ticks_per_picture_minus_1
        }
        decoder_model_info_present = r.bit()?;
        if decoder_model_info_present {
            buffer_delay_length = r.u32(5)? + 1;
            r.skip(32 + 5 + 5)?;
        }
    }
    let initial_display_delay_present = r.bit()?;
    let operating_points = r.u32(5)? + 1;
    for i in 0..operating_points {
        r.skip(12)?; // operating_point_idc
        let level = r.u32(5)? as u8;
        let tier = if level > 7 { r.bit()? } else { false };
        if i == 0 {
            info.level = level;
            info.tier = tier;
        }
        if decoder_model_info_present && r.bit()? {
            r.skip(2 * buffer_delay_length as usize + 1)?;
        }
        if initial_display_delay_present && r.bit()? {
            r.skip(4)?;
        }
    }
    Ok(())
}

/// `color_config()`: depth, monochrome and chroma subsampling.
fn read_color_config(r: &mut BitReader<'_>, info: &mut SequenceInfo) -> Result<(), BitsError> {
    info.high_bitdepth = r.bit()?;
    if info.profile == 2 && info.high_bitdepth {
        info.twelve_bit = r.bit()?;
    }
    info.monochrome = if info.profile == 1 { false } else { r.bit()? };
    let (mut primaries, mut transfer, mut matrix) = (2, 2, 2);
    if r.bit()? {
        primaries = r.u32(8)?;
        transfer = r.u32(8)?;
        matrix = r.u32(8)?;
    }
    if info.monochrome {
        info.subsampling_x = true;
        info.subsampling_y = true;
        return Ok(());
    }
    if primaries == 1 && transfer == 13 && matrix == 0 {
        return Ok(()); // sRGB 4:4:4
    }
    r.bit()?; // color_range
    match info.profile {
        0 => {
            info.subsampling_x = true;
            info.subsampling_y = true;
        }
        1 => {}
        _ => {
            if info.twelve_bit {
                info.subsampling_x = r.bit()?;
                if info.subsampling_x {
                    info.subsampling_y = r.bit()?;
                }
            } else {
                info.subsampling_x = true;
            }
        }
    }
    if info.subsampling_x && info.subsampling_y {
        info.chroma_sample_position = r.u32(2)? as u8;
    }
    Ok(())
}

/// The `av1C` payload of a stream, from its first keyframe.
pub fn config_of(keyframe: &[u8]) -> Result<Vec<u8>, MuxError> {
    let obus = split(keyframe)?;
    let header = obus
        .iter()
        .find(|o| o.kind == obu_type::SEQUENCE_HEADER)
        .ok_or(MuxError::Codec("no sequence header in the first keyframe"))?;
    config_record(header)
}

/// Builds the `av1C` payload, with the sequence header OBU as its config OBU.
fn config_record(sequence_header: &Obu<'_>) -> Result<Vec<u8>, MuxError> {
    let info = parse_sequence_header(sequence_header.payload)?;
    let mut out = vec![
        0x81, // marker, version 1
        (info.profile << 5) | (info.level & 0x1f),
        (u8::from(info.tier) << 7)
            | (u8::from(info.high_bitdepth) << 6)
            | (u8::from(info.twelve_bit) << 5)
            | (u8::from(info.monochrome) << 4)
            | (u8::from(info.subsampling_x) << 3)
            | (u8::from(info.subsampling_y) << 2)
            | (info.chroma_sample_position & 3),
        0, // no initial presentation delay
    ];
    write_obu(&mut out, sequence_header);
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::{Obu, config_record, obu_type, parse_sequence_header, split, to_sample};
    use crate::bits::BitWriter;

    /// A profile-0 1920x1080 sequence header, level 4.0, no timing info.
    fn sequence_header() -> Vec<u8> {
        let mut w = BitWriter::new();
        w.bits(0, 3); // profile 0
        w.bit(false); // still_picture
        w.bit(false); // reduced header
        w.bit(false); // timing info
        w.bit(false); // initial display delay
        w.bits(0, 5); // one operating point
        w.bits(0, 12); // idc
        w.bits(8, 5); // level 4.0
        w.bit(false); // tier
        w.bits(10, 4); // width bits - 1
        w.bits(10, 4); // height bits - 1
        w.bits(1919, 11);
        w.bits(1079, 11);
        w.bit(false); // frame ids
        w.bits(0, 3);
        w.bits(0, 4);
        w.bit(true); // order hint
        w.bits(0, 2);
        w.bit(true); // choose screen content tools -> 2
        w.bit(true); // choose integer mv
        w.bits(6, 3); // order hint bits
        w.bits(0, 3);
        w.bit(false); // 8-bit
        w.bit(false); // not mono
        w.bit(true); // color description
        w.bits(1, 8);
        w.bits(1, 8);
        w.bits(1, 8);
        w.bit(false); // limited range
        w.bits(0, 2); // chroma sample position
        w.bit(false); // separate_uv_delta_q
        w.trailing_bits();
        w.finish()
    }

    #[test]
    fn parses_level_size_and_subsampling() {
        let info = parse_sequence_header(&sequence_header()).unwrap();
        assert_eq!((info.profile, info.level), (0, 8));
        assert_eq!((info.max_width, info.max_height), (1920, 1080));
        assert!(info.subsampling_x && info.subsampling_y);
    }

    #[test]
    fn samples_drop_delimiters_and_records_carry_the_header() {
        let header = sequence_header();
        let mut stream = vec![0x12, 0]; // temporal delimiter, size 0
        stream.push(0x0a); // sequence header with size
        crate::bits::write_leb128(&mut stream, header.len() as u64);
        stream.extend_from_slice(&header);
        stream.extend_from_slice(&[0x32, 2, 0xaa, 0xbb]); // frame OBU, size 2
        let sample = to_sample(&stream).unwrap();
        let obus = split(&sample).unwrap();
        assert_eq!(obus.len(), 2);
        assert_eq!(obus[0].kind, obu_type::SEQUENCE_HEADER);
        assert_eq!(obus[1].payload, [0xaa, 0xbb]);
        let record = config_record(&Obu {
            kind: 1,
            header: &[0x0a],
            payload: &header,
        })
        .unwrap();
        assert_eq!(&record[..4], &[0x81, 8, 0b0000_1100, 0]);
    }
}
