//! H.264 decoder configuration (`avcC`, ISO/IEC 14496-15 section 5.3.3).

use crate::MuxError;
use crate::bits::BitReader;
use crate::nal::to_rbsp;

/// What `avcC` needs from a sequence parameter set.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SpsInfo {
    /// `profile_idc`.
    pub profile: u8,
    /// The constraint flags byte.
    pub compatibility: u8,
    /// `level_idc`.
    pub level: u8,
    /// `chroma_format_idc` (1 is 4:2:0).
    pub chroma_format: u32,
    /// `bit_depth_luma_minus8`.
    pub bit_depth_luma_minus8: u32,
    /// `bit_depth_chroma_minus8`.
    pub bit_depth_chroma_minus8: u32,
}

/// Profiles whose SPS carries chroma format and bit depth, and whose `avcC` gets the
/// extension fields.
fn is_high(profile: u8) -> bool {
    matches!(
        profile,
        100 | 110 | 122 | 244 | 44 | 83 | 86 | 118 | 128 | 138 | 139 | 134 | 135
    )
}

/// Parses the start of an SPS NAL unit (header byte included).
pub fn parse_sps(nal: &[u8]) -> Result<SpsInfo, MuxError> {
    let rbsp = to_rbsp(nal);
    if rbsp.len() < 4 {
        return Err(MuxError::Codec("H.264 SPS too short"));
    }
    let (profile, compatibility, level) = (rbsp[1], rbsp[2], rbsp[3]);
    let mut info = SpsInfo {
        profile,
        compatibility,
        level,
        chroma_format: 1,
        bit_depth_luma_minus8: 0,
        bit_depth_chroma_minus8: 0,
    };
    if is_high(profile) {
        let bad = |_| MuxError::Codec("H.264 SPS truncated");
        let mut r = BitReader::new(&rbsp[4..]);
        r.ue().map_err(bad)?; // seq_parameter_set_id
        info.chroma_format = r.ue().map_err(bad)?;
        if info.chroma_format == 3 {
            r.bit().map_err(bad)?; // separate_colour_plane_flag
        }
        info.bit_depth_luma_minus8 = r.ue().map_err(bad)?;
        info.bit_depth_chroma_minus8 = r.ue().map_err(bad)?;
    }
    Ok(info)
}

/// Builds the `avcC` payload from one SPS and one or more PPS (NAL units with
/// headers, without start codes). Lengths in samples are 4 bytes.
pub fn config_record(sps: &[u8], pps: &[&[u8]]) -> Result<Vec<u8>, MuxError> {
    let info = parse_sps(sps)?;
    let mut out = vec![
        1,
        info.profile,
        info.compatibility,
        info.level,
        0xfc | 3, // reserved, lengthSizeMinusOne = 3
        0xe0 | 1, // reserved, one SPS
    ];
    push_u16_prefixed(&mut out, sps)?;
    out.push(u8::try_from(pps.len()).map_err(|_| MuxError::Codec("too many PPS"))?);
    for unit in pps {
        push_u16_prefixed(&mut out, unit)?;
    }
    if is_high(info.profile) {
        out.push(0xfc | (info.chroma_format as u8 & 3));
        out.push(0xf8 | (info.bit_depth_luma_minus8 as u8 & 7));
        out.push(0xf8 | (info.bit_depth_chroma_minus8 as u8 & 7));
        out.push(0); // no SPS extensions
    }
    Ok(out)
}

pub(crate) fn push_u16_prefixed(out: &mut Vec<u8>, unit: &[u8]) -> Result<(), MuxError> {
    let len = u16::try_from(unit.len()).map_err(|_| MuxError::Codec("parameter set too long"))?;
    out.extend_from_slice(&len.to_be_bytes());
    out.extend_from_slice(unit);
    Ok(())
}

/// The parameter sets an `avcC` payload carries: every SPS, then every PPS.
pub fn parameter_sets(record: &[u8]) -> Result<Vec<Vec<u8>>, MuxError> {
    let short = MuxError::Codec("avcC ends early");
    let mut at = 5;
    let mut out = Vec::new();
    for mask in [0x1f, 0xff] {
        let count = usize::from(*record.get(at).ok_or(short.clone())? & mask);
        at += 1;
        for _ in 0..count {
            let len = usize::from(u16::from_be_bytes([
                *record.get(at).ok_or(short.clone())?,
                *record.get(at + 1).ok_or(short.clone())?,
            ]));
            out.push(
                record
                    .get(at + 2..at + 2 + len)
                    .ok_or(short.clone())?
                    .to_vec(),
            );
            at += 2 + len;
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::{config_record, parameter_sets, parse_sps};

    #[test]
    fn parameter_sets_come_back_out_of_the_record() {
        let sps = [0x67, 66, 0xc0, 40, 0xf4];
        let pps: [&[u8]; 2] = [&[0x68, 0xce, 0x38, 0x80], &[0x68, 0x01]];
        let record = config_record(&sps, &pps).unwrap();
        assert_eq!(
            parameter_sets(&record).unwrap(),
            vec![sps.to_vec(), pps[0].to_vec(), pps[1].to_vec()]
        );
        assert!(parameter_sets(&record[..record.len() - 1]).is_err());
    }

    #[test]
    fn baseline_record_has_no_extension() {
        // profile 66, constraints 0xc0, level 40, then ue fields.
        let sps = [0x67, 66, 0xc0, 40, 0xf4];
        let info = parse_sps(&sps).unwrap();
        assert_eq!((info.profile, info.level), (66, 40));
        let record = config_record(&sps, &[&[0x68, 0xce, 0x38, 0x80]]).unwrap();
        assert_eq!(&record[..6], &[1, 66, 0xc0, 40, 0xff, 0xe1]);
        assert_eq!(record.len(), 6 + 2 + 5 + 1 + 2 + 4);
    }

    #[test]
    fn high_profile_reads_chroma_and_depth() {
        // profile 100: sps_id ue(0)=1, chroma ue(1)=010, luma ue(0)=1, chroma ue(0)=1.
        let sps = [0x67, 100, 0, 51, 0b1010_1100];
        let info = parse_sps(&sps).unwrap();
        assert_eq!(info.chroma_format, 1);
        assert_eq!(info.bit_depth_luma_minus8, 0);
        let record = config_record(&sps, &[&[0x68, 1]]).unwrap();
        assert_eq!(&record[record.len() - 4..], &[0xfd, 0xf8, 0xf8, 0]);
    }
}
