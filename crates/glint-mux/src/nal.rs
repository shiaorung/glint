//! NAL units for H.264 and HEVC: Annex B framing (start codes), emulation prevention,
//! and the unit types the muxer cares about.

use glint_core::media::Codec;

/// Splits an Annex B stream into NAL units, without start codes. Accepts 3- and
/// 4-byte start codes and drops trailing zero bytes of each unit.
pub fn split_annex_b(data: &[u8]) -> Vec<&[u8]> {
    let mut starts = Vec::new();
    let mut i = 0;
    while i + 2 < data.len() {
        // A start code begins with a zero: skip to the next one.
        match first_zero(&data[i..data.len() - 2]) {
            Some(skip) => i += skip,
            None => break,
        }
        if data[i + 1] == 0 && data[i + 2] == 1 {
            starts.push(i + 3);
            i += 3;
        } else {
            i += 1;
        }
    }
    let mut units = Vec::with_capacity(starts.len());
    for (n, &start) in starts.iter().enumerate() {
        let mut end = starts.get(n + 1).map_or(data.len(), |next| next - 3);
        while end > start && data[end - 1] == 0 {
            end -= 1;
        }
        if end > start {
            units.push(&data[start..end]);
        }
    }
    units
}

/// Splits an MP4 sample (each NAL unit after a 4-byte big-endian length) into its
/// NAL units. A length running past the end ends the list.
pub fn split_sample(data: &[u8]) -> Vec<&[u8]> {
    let mut units = Vec::new();
    let mut at = 0;
    while at + 4 <= data.len() {
        let len = u32::from_be_bytes([data[at], data[at + 1], data[at + 2], data[at + 3]]) as usize;
        let Some(unit) = data.get(at + 4..at + 4 + len) else {
            break;
        };
        units.push(unit);
        at += 4 + len;
    }
    units
}

/// Joins NAL units into an MP4 sample: each after its 4-byte big-endian length.
pub fn join_sample<'a>(units: impl IntoIterator<Item = &'a [u8]>) -> Vec<u8> {
    let mut out = Vec::new();
    for unit in units {
        out.extend_from_slice(&(unit.len() as u32).to_be_bytes());
        out.extend_from_slice(unit);
    }
    out
}

/// Joins NAL units into Annex B with 4-byte start codes.
pub fn join_annex_b<'a>(units: impl IntoIterator<Item = &'a [u8]>) -> Vec<u8> {
    let mut out = Vec::new();
    for unit in units {
        out.extend_from_slice(&[0, 0, 0, 1]);
        out.extend_from_slice(unit);
    }
    out
}

/// Removes emulation-prevention bytes (`00 00 03` becomes `00 00`), turning a NAL
/// payload into its raw byte sequence payload.
pub fn to_rbsp(nal: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(nal.len());
    let mut zeros = 0;
    for &byte in nal {
        if zeros >= 2 && byte == 3 {
            zeros = 0;
            continue;
        }
        zeros = if byte == 0 { zeros + 1 } else { 0 };
        out.push(byte);
    }
    out
}

/// Inserts emulation-prevention bytes so no start code can appear inside a unit.
/// Copies the runs between insertions whole: only a zero byte can start one.
pub fn from_rbsp(rbsp: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(rbsp.len() + rbsp.len() / 64);
    let (mut copied, mut zeros, mut at) = (0, 0, 0);
    while at < rbsp.len() {
        if zeros == 0 {
            // Bytes before the next zero cannot need an insertion.
            match first_zero(&rbsp[at..]) {
                Some(skip) => at += skip,
                None => break,
            }
        }
        let byte = rbsp[at];
        if zeros >= 2 && byte <= 3 {
            out.extend_from_slice(&rbsp[copied..at]);
            out.push(3);
            copied = at;
            zeros = 0;
        }
        zeros = if byte == 0 { zeros + 1 } else { 0 };
        at += 1;
    }
    out.extend_from_slice(&rbsp[copied..]);
    out
}

/// Where the first zero byte of `data` is, read eight bytes at a time: the scans
/// above skip to it, as nothing else can begin a start code or need an insertion.
fn first_zero(data: &[u8]) -> Option<usize> {
    const LOW: u64 = 0x0101_0101_0101_0101;
    const HIGH: u64 = 0x8080_8080_8080_8080;
    let words = data.as_chunks::<8>().0;
    // A word holds a zero byte exactly when this sets a high bit.
    let found = words.iter().position(|w| {
        let x = u64::from_le_bytes(*w);
        x.wrapping_sub(LOW) & !x & HIGH != 0
    });
    let from = found.map_or(words.len() * 8, |n| n * 8);
    data[from..].iter().position(|&b| b == 0).map(|i| from + i)
}

/// What a NAL unit is, in the terms the muxer needs.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    /// Video parameter set (HEVC only).
    Vps,
    /// Sequence parameter set.
    Sps,
    /// Picture parameter set.
    Pps,
    /// Access unit delimiter, filler data or end of sequence: framing MP4 does not need.
    Framing,
    /// An IDR (or HEVC IRAP) slice: a random-access point.
    KeySlice,
    /// Anything else: other slices, SEI.
    Other,
}

/// The type number of a NAL unit.
pub fn nal_type(codec: Codec, nal: &[u8]) -> u8 {
    match (codec, nal.first()) {
        (Codec::H264, Some(b)) => b & 0x1f,
        (Codec::Hevc, Some(b)) => (b >> 1) & 0x3f,
        _ => u8::MAX,
    }
}

/// Classifies a NAL unit.
pub fn kind(codec: Codec, nal: &[u8]) -> Kind {
    let t = nal_type(codec, nal);
    match codec {
        Codec::H264 => match t {
            7 => Kind::Sps,
            8 => Kind::Pps,
            9..=12 => Kind::Framing,
            5 => Kind::KeySlice,
            _ => Kind::Other,
        },
        Codec::Hevc => match t {
            32 => Kind::Vps,
            33 => Kind::Sps,
            34 => Kind::Pps,
            35..=38 => Kind::Framing,
            16..=21 => Kind::KeySlice,
            _ => Kind::Other,
        },
        Codec::Av1 => Kind::Other,
    }
}

#[cfg(test)]
mod tests {
    use super::{
        first_zero, from_rbsp, join_annex_b, join_sample, split_annex_b, split_sample, to_rbsp,
    };

    #[test]
    fn samples_carry_lengths_and_split_back() {
        let units: [&[u8]; 3] = [&[0x40, 1], &[0x26, 1, 0xaf, 0, 0, 3], &[0x02]];
        let sample = join_sample(units);
        assert_eq!(&sample[..6], &[0, 0, 0, 2, 0x40, 1]);
        assert_eq!(split_sample(&sample), units);
        // A length past the end stops the list where it breaks.
        assert_eq!(split_sample(&sample[..sample.len() - 1]), &units[..2]);
        assert!(split_sample(&[0, 0]).is_empty());
    }

    #[test]
    fn splits_both_start_code_lengths() {
        let stream = [
            0, 0, 0, 1, 0x67, 1, 2, 0, 0, 1, 0x68, 3, 0, 0, 0, 1, 0x65, 9,
        ];
        let units = split_annex_b(&stream);
        assert_eq!(units, [&[0x67, 1, 2][..], &[0x68, 3], &[0x65, 9]]);
        assert_eq!(split_annex_b(&join_annex_b(units.clone())), units);
    }

    #[test]
    fn the_first_zero_is_found_wherever_it_is() {
        for len in 0..40 {
            for at in 0..=len {
                let mut data = vec![0x80u8; len];
                if at < len {
                    data[at] = 0;
                    data[len - 1] = 0;
                }
                let want = (at < len).then_some(at);
                assert_eq!(first_zero(&data), want, "{len} {at}");
            }
        }
        // Bytes that borrow across lanes (0x01 after 0x00) are not mistaken for zeros.
        assert_eq!(first_zero(&[1, 1, 1, 1, 1, 1, 1, 1, 0x81, 0]), Some(9));
    }

    #[test]
    fn emulation_prevention_round_trips() {
        let rbsp = [0, 0, 0, 0, 1, 0, 0, 2, 0, 0, 3, 0, 0, 4, 5];
        let nal = from_rbsp(&rbsp);
        assert_eq!(
            nal,
            [0, 0, 3, 0, 0, 3, 1, 0, 0, 3, 2, 0, 0, 3, 3, 0, 0, 4, 5]
        );
        assert_eq!(to_rbsp(&nal), rbsp);
        for window in nal.windows(3) {
            assert!(!(window[0] == 0 && window[1] == 0 && window[2] <= 2));
        }
    }
}
