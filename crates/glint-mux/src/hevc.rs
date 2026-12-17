//! HEVC decoder configuration (`hvcC`, ISO/IEC 14496-15 section 8.3.3).

use crate::MuxError;
use crate::avc::push_u16_prefixed;
use crate::bits::{BitReader, BitsError};
use crate::nal::to_rbsp;

/// What `hvcC` needs from a sequence parameter set.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SpsInfo {
    /// `general_profile_space`, `general_tier_flag`, `general_profile_idc` packed as
    /// in the record's second byte.
    pub profile_byte: u8,
    /// `general_profile_compatibility_flags`.
    pub compatibility: u32,
    /// The 48 constraint indicator bits.
    pub constraints: u64,
    /// `general_level_idc`.
    pub level: u8,
    /// `chroma_format_idc`.
    pub chroma_format: u32,
    /// `bit_depth_luma_minus8`.
    pub bit_depth_luma_minus8: u32,
    /// `bit_depth_chroma_minus8`.
    pub bit_depth_chroma_minus8: u32,
    /// `sps_max_sub_layers_minus1 + 1`.
    pub temporal_layers: u8,
    /// `sps_temporal_id_nesting_flag`.
    pub temporal_id_nested: bool,
    /// Picture width in luma samples.
    pub width: u32,
    /// Picture height in luma samples.
    pub height: u32,
}

/// Parses the start of an SPS NAL unit (2-byte header included).
pub fn parse_sps(nal: &[u8]) -> Result<SpsInfo, MuxError> {
    let rbsp = to_rbsp(nal);
    let body = rbsp.get(2..).ok_or(MuxError::Codec("HEVC SPS too short"))?;
    read_sps(&mut BitReader::new(body)).map_err(|_| MuxError::Codec("HEVC SPS truncated"))
}

fn read_sps(r: &mut BitReader<'_>) -> Result<SpsInfo, BitsError> {
    r.skip(4)?; // sps_video_parameter_set_id
    let max_sub_layers_minus1 = r.u32(3)?;
    let temporal_id_nested = r.bit()?;
    // profile_tier_level(1, max_sub_layers_minus1)
    let profile_byte = r.u32(8)? as u8;
    let compatibility = r.u32(32)?;
    let constraints = r.bits(48)?;
    let level = r.u32(8)? as u8;
    let mut sub_profile = [false; 8];
    let mut sub_level = [false; 8];
    for i in 0..max_sub_layers_minus1 as usize {
        sub_profile[i] = r.bit()?;
        sub_level[i] = r.bit()?;
    }
    if max_sub_layers_minus1 > 0 {
        for _ in max_sub_layers_minus1..8 {
            r.skip(2)?;
        }
    }
    for i in 0..max_sub_layers_minus1 as usize {
        if sub_profile[i] {
            r.skip(88)?;
        }
        if sub_level[i] {
            r.skip(8)?;
        }
    }
    r.ue()?; // sps_seq_parameter_set_id
    let chroma_format = r.ue()?;
    if chroma_format == 3 {
        r.bit()?; // separate_colour_plane_flag
    }
    let width = r.ue()?;
    let height = r.ue()?;
    if r.bit()? {
        for _ in 0..4 {
            r.ue()?; // conformance window offsets
        }
    }
    let bit_depth_luma_minus8 = r.ue()?;
    let bit_depth_chroma_minus8 = r.ue()?;
    Ok(SpsInfo {
        profile_byte,
        compatibility,
        constraints,
        level,
        chroma_format,
        bit_depth_luma_minus8,
        bit_depth_chroma_minus8,
        temporal_layers: (max_sub_layers_minus1 + 1) as u8,
        temporal_id_nested,
        width,
        height,
    })
}

/// Builds the `hvcC` payload from one VPS, one SPS and one or more PPS (NAL units
/// with headers, without start codes). Lengths in samples are 4 bytes. Every array is
/// marked complete, as `hvc1` requires.
pub fn config_record(vps: &[u8], sps: &[u8], pps: &[&[u8]]) -> Result<Vec<u8>, MuxError> {
    let info = parse_sps(sps)?;
    let mut out = vec![1, info.profile_byte];
    out.extend_from_slice(&info.compatibility.to_be_bytes());
    out.extend_from_slice(&info.constraints.to_be_bytes()[2..]);
    out.push(info.level);
    out.extend_from_slice(&[0xf0, 0x00]); // reserved, min_spatial_segmentation_idc = 0
    out.push(0xfc); // reserved, parallelismType = 0 (unknown)
    out.push(0xfc | (info.chroma_format as u8 & 3));
    out.push(0xf8 | (info.bit_depth_luma_minus8 as u8 & 7));
    out.push(0xf8 | (info.bit_depth_chroma_minus8 as u8 & 7));
    out.extend_from_slice(&[0, 0]); // avgFrameRate unknown
    out.push(((info.temporal_layers & 7) << 3) | (u8::from(info.temporal_id_nested) << 2) | 3);
    out.push(3); // three arrays
    for (nal_type, units) in [(32u8, vec![vps]), (33, vec![sps]), (34, pps.to_vec())] {
        out.push(0x80 | nal_type); // array_completeness = 1
        let count =
            u16::try_from(units.len()).map_err(|_| MuxError::Codec("too many parameter sets"))?;
        out.extend_from_slice(&count.to_be_bytes());
        for unit in units {
            push_u16_prefixed(&mut out, unit)?;
        }
    }
    Ok(out)
}

/// The parameter sets an `hvcC` payload carries, array by array (VPS, SPS, PPS
/// as written).
pub fn parameter_sets(record: &[u8]) -> Result<Vec<Vec<u8>>, MuxError> {
    let short = || MuxError::Codec("hvcC ends early");
    let byte = |at: usize| record.get(at).copied().ok_or_else(short);
    let u16_at = |at: usize| -> Result<usize, MuxError> {
        Ok(usize::from(u16::from_be_bytes([byte(at)?, byte(at + 1)?])))
    };
    let arrays = byte(22)?;
    let mut at = 23;
    let mut out = Vec::new();
    for _ in 0..arrays {
        let count = u16_at(at + 1)?;
        at += 3;
        for _ in 0..count {
            let len = u16_at(at)?;
            out.push(record.get(at + 2..at + 2 + len).ok_or_else(short)?.to_vec());
            at += 2 + len;
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::{config_record, parameter_sets, parse_sps};
    use crate::bits::BitWriter;
    use crate::nal::from_rbsp;

    /// A Main-profile 1920x1080 SPS start, written field by field.
    fn sps() -> Vec<u8> {
        let mut w = BitWriter::new();
        w.bits(0x4201, 16); // NAL header: type 33
        w.bits(0, 4); // vps id
        w.bits(0, 3); // max_sub_layers_minus1
        w.bit(true); // temporal_id_nesting
        w.bits(0x01, 8); // profile space 0, tier 0, profile 1 (Main)
        w.bits(0x6000_0000, 32); // compatibility: Main and Main 10
        w.bits(0x9000_0000_0000, 48); // progressive + frame-only
        w.bits(123, 8); // level 4.1
        w.ue(0); // sps id
        w.ue(1); // 4:2:0
        w.ue(1920);
        w.ue(1088);
        w.bit(true); // conformance window
        w.ue(0);
        w.ue(0);
        w.ue(0);
        w.ue(4);
        w.ue(0); // luma depth 8
        w.ue(0); // chroma depth 8
        w.trailing_bits();
        from_rbsp(&w.finish())
    }

    #[test]
    fn parses_profile_tier_level_and_format() {
        let info = parse_sps(&sps()).unwrap();
        assert_eq!(info.profile_byte, 1);
        assert_eq!(info.level, 123);
        assert_eq!(info.compatibility, 0x6000_0000);
        assert_eq!(info.constraints, 0x9000_0000_0000);
        assert_eq!((info.width, info.height), (1920, 1088));
        assert_eq!(info.chroma_format, 1);
        assert!(info.temporal_id_nested);
    }

    #[test]
    fn record_layout() {
        let sps = sps();
        let record = config_record(&[0x40, 1, 2], &sps, &[&[0x44, 1, 3]]).unwrap();
        assert_eq!(record[0], 1);
        assert_eq!(record[1], 1);
        assert_eq!(record[12], 123);
        assert_eq!(record[21], 0b0000_1111, "1 layer, nested, 4-byte lengths");
        assert_eq!(record[22], 3);
        assert_eq!(record[23], 0x80 | 32);
    }

    #[test]
    fn parameter_sets_come_back_out_of_the_record() {
        let vps = vec![0x40, 0x01, 0x0c];
        let sps = sps();
        let pps: [&[u8]; 1] = [&[0x44, 0x01, 0xc1]];
        let record = config_record(&vps, &sps, &pps).unwrap();
        assert_eq!(
            parameter_sets(&record).unwrap(),
            vec![vps, sps, pps[0].to_vec()]
        );
        assert!(parameter_sets(&record[..record.len() - 2]).is_err());
    }
}
