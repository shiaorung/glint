//! Audio encode behind [`AudioEncoder`]: the master format in, packets of
//! [`AudioInfo::PACKET_FRAMES`] frames out, each stamped with the stream frame its
//! sound starts at, so the caller can place it on the service clock.
//!
//! - [`PcmEncoder`]: 16-bit PCM, no delay, anywhere. The test codec.
//! - `mf::MfAac` (Windows): AAC-LC through the Media Foundation encoder.

use std::sync::Arc;

use glint_core::audio::{CHANNELS, RATE};
use glint_core::media::{AudioCodec, AudioInfo};

use crate::EncodeError;

/// One encoded packet.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AudioPacket {
    /// Stream frame where the packet's sound starts (negative for an encoder's
    /// priming packets, which come before the first input frame).
    pub frame: i64,
    /// Encoded bytes.
    pub data: Vec<u8>,
}

/// Something that encodes the master format.
pub trait AudioEncoder: Send {
    /// The stream it produces.
    fn info(&self) -> AudioInfo;

    /// Encoder name and version, for the sidecar.
    fn backend(&self) -> String;

    /// One packet of encoded silence, to fill holes in a clip.
    fn silence(&self) -> Arc<[u8]>;

    /// Feeds interleaved samples, continuing the stream; returns finished packets.
    fn encode(&mut self, samples: &[f32]) -> Result<Vec<AudioPacket>, EncodeError>;
}

/// 16-bit little-endian PCM in 1024-frame packets.
#[derive(Debug, Default)]
pub struct PcmEncoder {
    pending: Vec<f32>,
    frames: u64,
}

impl PcmEncoder {
    /// A fresh stream.
    pub fn new() -> Self {
        Self::default()
    }
}

fn to_i16(sample: f32) -> i16 {
    (sample.clamp(-1.0, 1.0) * 32767.0).round() as i16
}

impl AudioEncoder for PcmEncoder {
    fn info(&self) -> AudioInfo {
        AudioInfo {
            codec: AudioCodec::Pcm,
            rate: RATE,
            channels: CHANNELS as u16,
            bitrate: 0,
        }
    }

    fn backend(&self) -> String {
        "PCM (test)".into()
    }

    fn silence(&self) -> Arc<[u8]> {
        Arc::from(vec![0u8; AudioInfo::PACKET_FRAMES as usize * CHANNELS * 2])
    }

    fn encode(&mut self, samples: &[f32]) -> Result<Vec<AudioPacket>, EncodeError> {
        self.pending.extend_from_slice(samples);
        let per = AudioInfo::PACKET_FRAMES as usize * CHANNELS;
        let mut out = Vec::new();
        while self.pending.len() >= per {
            let data = self.pending[..per]
                .iter()
                .flat_map(|s| to_i16(*s).to_le_bytes())
                .collect();
            self.pending.drain(..per);
            out.push(AudioPacket {
                frame: i64::try_from(self.frames).unwrap_or(i64::MAX),
                data,
            });
            self.frames += u64::from(AudioInfo::PACKET_FRAMES);
        }
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use super::{AudioEncoder, PcmEncoder};

    #[test]
    fn pcm_packs_whole_packets_and_numbers_their_frames() {
        let mut e = PcmEncoder::new();
        assert!(e.encode(&vec![0.5; 1000 * 2]).unwrap().is_empty());
        let packets = e.encode(&vec![-1.0; 1100 * 2]).unwrap();
        assert_eq!(packets.len(), 2);
        assert_eq!((packets[0].frame, packets[1].frame), (0, 1024));
        assert_eq!(packets[0].data.len(), 4096);
        assert_eq!(&packets[0].data[..2], &16384i16.to_le_bytes());
        assert_eq!(&packets[1].data[..2], &(-32767i16).to_le_bytes());
        assert_eq!(e.silence().len(), 4096);
    }
}
