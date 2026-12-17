//! `<stem>.peaks`: every audio track's waveform peaks, for the editor's lanes
//! and the library. Written at save time from peaks taken before encoding, so
//! nothing needs decoding to draw a waveform.
//!
//! Little-endian binary:
//! - magic `GLPK`, format version (u16), frames per peak (u16), frame rate (u32),
//!   track count (u16);
//! - per track: role (u8: 0 game, 1 mic, 2 app), peak count (u32), then the peaks
//!   (u16 each, 0 to 32767, the loudest sample of each bucket).
//!
//! The fixture `fixtures/peaks/v1.hex` pins the format; a change needs a new version.

use crate::config::TrackRole;

/// File magic.
pub const MAGIC: [u8; 4] = *b"GLPK";
/// Format version this build writes and reads.
pub const VERSION: u16 = 1;

/// A clip's peaks.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Peaks {
    /// Frames per peak.
    pub bucket_frames: u16,
    /// Frames per second.
    pub rate: u32,
    /// Each track's role and peaks, in the clip's track order.
    pub tracks: Vec<(TrackRole, Vec<u16>)>,
}

/// Why a peaks file could not be read.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum PeaksError {
    /// Not a peaks file.
    #[error("not a peaks file")]
    Magic,
    /// Written by a newer Glint.
    #[error("peaks format {0}, this build reads {VERSION}")]
    Version(u16),
    /// Cut short.
    #[error("the peaks file is truncated")]
    Truncated,
}

fn role_byte(role: TrackRole) -> u8 {
    match role {
        TrackRole::Game => 0,
        TrackRole::Mic => 1,
        TrackRole::App => 2,
        // A new value read by older builds as an app (their catch-all): no shape change.
        TrackRole::Mix => 3,
    }
}

/// The file's bytes.
pub fn encode(peaks: &Peaks) -> Vec<u8> {
    let mut out = Vec::new();
    out.extend_from_slice(&MAGIC);
    out.extend_from_slice(&VERSION.to_le_bytes());
    out.extend_from_slice(&peaks.bucket_frames.to_le_bytes());
    out.extend_from_slice(&peaks.rate.to_le_bytes());
    out.extend_from_slice(&(peaks.tracks.len() as u16).to_le_bytes());
    for (role, values) in &peaks.tracks {
        out.push(role_byte(*role));
        out.extend_from_slice(&(values.len() as u32).to_le_bytes());
        for v in values {
            out.extend_from_slice(&v.to_le_bytes());
        }
    }
    out
}

/// Reads a file written by [`encode`].
pub fn decode(bytes: &[u8]) -> Result<Peaks, PeaksError> {
    let mut at = 0usize;
    let mut take = |n: usize| -> Result<&[u8], PeaksError> {
        let out = bytes.get(at..at + n).ok_or(PeaksError::Truncated)?;
        at += n;
        Ok(out)
    };
    if take(4)? != MAGIC {
        return Err(PeaksError::Magic);
    }
    let u16_at = |b: &[u8]| u16::from_le_bytes([b[0], b[1]]);
    let version = u16_at(take(2)?);
    if version != VERSION {
        return Err(PeaksError::Version(version));
    }
    let bucket_frames = u16_at(take(2)?);
    let r = take(4)?;
    let rate = u32::from_le_bytes([r[0], r[1], r[2], r[3]]);
    let count = u16_at(take(2)?);
    let mut tracks = Vec::new();
    for _ in 0..count {
        let role = match take(1)?[0] {
            0 => TrackRole::Game,
            1 => TrackRole::Mic,
            3 => TrackRole::Mix,
            _ => TrackRole::App,
        };
        let n = take(4)?;
        let n = u32::from_le_bytes([n[0], n[1], n[2], n[3]]) as usize;
        let values = take(n.checked_mul(2).ok_or(PeaksError::Truncated)?)?
            .as_chunks::<2>()
            .0
            .iter()
            .map(|b| u16::from_le_bytes(*b))
            .collect();
        tracks.push((role, values));
    }
    Ok(Peaks {
        bucket_frames,
        rate,
        tracks,
    })
}

#[cfg(test)]
mod tests {
    use super::{Peaks, PeaksError, decode, encode};
    use crate::config::TrackRole;
    use std::path::PathBuf;

    fn sample() -> Peaks {
        Peaks {
            bucket_frames: 256,
            rate: 48_000,
            tracks: vec![
                (TrackRole::Game, vec![0, 32767, 1200]),
                (TrackRole::Mic, vec![7]),
            ],
        }
    }

    #[test]
    fn round_trips_and_refuses_what_it_cannot_read() {
        let bytes = encode(&sample());
        assert_eq!(decode(&bytes).unwrap(), sample());
        assert_eq!(
            decode(&bytes[..bytes.len() - 1]),
            Err(PeaksError::Truncated)
        );
        assert_eq!(decode(b"NOPE"), Err(PeaksError::Magic));
        let mut newer = bytes;
        newer[4] = 2;
        assert_eq!(decode(&newer), Err(PeaksError::Version(2)));
    }

    /// The format is pinned: the fixture decodes to the sample and the sample encodes
    /// to the fixture, byte for byte.
    #[test]
    fn matches_its_fixture() {
        let path = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/peaks/v1.hex");
        let text = std::fs::read_to_string(&path).unwrap();
        let hex: String = text
            .lines()
            .filter(|l| !l.starts_with('#'))
            .collect::<String>()
            .split_whitespace()
            .collect();
        let bytes: Vec<u8> = (0..hex.len())
            .step_by(2)
            .map(|i| u8::from_str_radix(&hex[i..i + 2], 16).unwrap())
            .collect();
        assert_eq!(decode(&bytes).unwrap(), sample());
        assert_eq!(encode(&sample()), bytes);
    }
}
