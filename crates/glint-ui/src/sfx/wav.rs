//! Minimal WAV encoding (32-bit float, mono) so cues can be heard in any player.

use super::synth::Rendered;

/// Encodes `rendered` as a WAVE_FORMAT_IEEE_FLOAT file.
pub fn encode(rendered: &Rendered) -> Vec<u8> {
    let data_len = u32::try_from(rendered.samples.len() * 4).unwrap_or(u32::MAX);
    let mut out = Vec::with_capacity(rendered.samples.len() * 4 + 58);
    let mut put = |bytes: &[u8]| out.extend_from_slice(bytes);
    put(b"RIFF");
    put(&(50 + data_len).to_le_bytes());
    put(b"WAVE");
    // fmt chunk, 18 bytes: format 3 = IEEE float.
    put(b"fmt ");
    put(&18u32.to_le_bytes());
    put(&3u16.to_le_bytes());
    put(&1u16.to_le_bytes());
    put(&rendered.sample_rate.to_le_bytes());
    put(&(rendered.sample_rate * 4).to_le_bytes());
    put(&4u16.to_le_bytes());
    put(&32u16.to_le_bytes());
    put(&0u16.to_le_bytes());
    // fact chunk, required for non-PCM formats.
    put(b"fact");
    put(&4u32.to_le_bytes());
    put(&u32::try_from(rendered.samples.len())
        .unwrap_or(u32::MAX)
        .to_le_bytes());
    put(b"data");
    put(&data_len.to_le_bytes());
    for sample in &rendered.samples {
        put(&sample.to_le_bytes());
    }
    out
}

#[cfg(test)]
mod tests {
    use super::encode;
    use crate::sfx::synth::Rendered;

    #[test]
    fn header_sizes_add_up() {
        let bytes = encode(&Rendered {
            sample_rate: 48_000,
            samples: vec![0.0, 0.5, -0.5],
        });
        assert_eq!(&bytes[0..4], b"RIFF");
        let riff = u32::from_le_bytes(bytes[4..8].try_into().unwrap()) as usize;
        assert_eq!(riff + 8, bytes.len());
        assert_eq!(bytes.len(), 58 + 12);
    }
}
