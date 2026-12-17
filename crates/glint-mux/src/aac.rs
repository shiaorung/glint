//! Audio sample-entry configuration: AAC-LC (`mp4a` + `esds`, ISO/IEC 14496-1 and -3)
//! and the PCM test codec (`ipcm` + `pcmC`, ISO/IEC 23003-5).

use glint_core::media::{AudioCodec, AudioInfo};

use crate::MuxError;

/// AAC sampling-frequency indexes (ISO/IEC 14496-3, table 1.18).
const RATES: [u32; 13] = [
    96_000, 88_200, 64_000, 48_000, 44_100, 32_000, 24_000, 22_050, 16_000, 12_000, 11_025, 8_000,
    7_350,
];

/// The two-byte AudioSpecificConfig for AAC-LC.
pub fn audio_specific_config(rate: u32, channels: u16) -> Result<[u8; 2], MuxError> {
    let index = RATES
        .iter()
        .position(|r| *r == rate)
        .ok_or(MuxError::Codec("AAC sample rate"))? as u16;
    if !(1..=7).contains(&channels) {
        return Err(MuxError::Codec("AAC channel count"));
    }
    // object type 2 (LC): 5 bits, frequency index: 4, channel configuration: 4, then
    // frame length, core coder and extension flags all 0.
    let bits: u16 = (2 << 11) | (index << 7) | (channels << 3);
    Ok(bits.to_be_bytes())
}

/// The AudioSpecificConfig inside an `esds` box body (version and flags first):
/// the payload of the DecoderSpecificInfo descriptor (tag 5), wherever it nests.
/// What an AAC decoder needs to start. `None` when there is none.
pub fn config_from_esds(esds: &[u8]) -> Option<Vec<u8>> {
    // One descriptor at `at`: its tag, where its body starts, and its length (the
    // length takes 1 to 4 bytes, 7 bits each, high bit for "more").
    fn header(data: &[u8], at: usize) -> Option<(u8, usize, usize)> {
        let tag = *data.get(at)?;
        let mut len = 0usize;
        let mut i = at + 1;
        for _ in 0..4 {
            let b = *data.get(i)?;
            len = (len << 7) | usize::from(b & 0x7F);
            i += 1;
            if b & 0x80 == 0 {
                break;
            }
        }
        Some((tag, i, len))
    }
    let (tag, body, len) = header(esds, 4)?;
    if tag != 0x03 {
        return None;
    }
    // ES_Descriptor: ES_ID (2), flags (1), then optional fields by flag.
    let flags = *esds.get(body + 2)?;
    let mut at = body + 3;
    if flags & 0x80 != 0 {
        at += 2; // dependsOn_ES_ID
    }
    if flags & 0x40 != 0 {
        at += 1 + usize::from(*esds.get(at)?); // URL
    }
    if flags & 0x20 != 0 {
        at += 2; // OCR_ES_Id
    }
    let es_end = (body + len).min(esds.len());
    while at < es_end {
        let (tag, inner, len) = header(esds, at)?;
        if tag == 0x04 {
            // DecoderConfigDescriptor: 13 fixed bytes, then its own descriptors.
            let mut d = inner + 13;
            let dc_end = (inner + len).min(esds.len());
            while d < dc_end {
                let (tag, data, len) = header(esds, d)?;
                if tag == 0x05 {
                    return esds.get(data..data + len).map(<[u8]>::to_vec);
                }
                d = data + len;
            }
            return None;
        }
        at = inner + len;
    }
    None
}

/// An MPEG-4 descriptor: tag, one-byte length (every one here is short), body.
fn descriptor(tag: u8, body: &[u8]) -> Vec<u8> {
    let mut out = vec![tag, body.len() as u8];
    out.extend_from_slice(body);
    out
}

/// An audio sample entry's names and configuration.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AudioEntry {
    /// Sample entry name (`mp4a`, `ipcm`).
    pub sample_entry: [u8; 4],
    /// Configuration box name (`esds`, `pcmC`).
    pub config_box: [u8; 4],
    /// Configuration box body, version and flags included.
    pub config: Vec<u8>,
}

/// The sample entry for `info`.
pub fn sample_entry(info: &AudioInfo) -> Result<AudioEntry, MuxError> {
    let (sample_entry, config_box, config) = entry_parts(info)?;
    Ok(AudioEntry {
        sample_entry,
        config_box,
        config,
    })
}

type Parts = ([u8; 4], [u8; 4], Vec<u8>);

fn entry_parts(info: &AudioInfo) -> Result<Parts, MuxError> {
    match info.codec {
        AudioCodec::Aac => {
            let asc = audio_specific_config(info.rate, info.channels)?;
            let mut decoder = vec![0x40, 0x15]; // MPEG-4 audio; audio stream
            decoder.extend_from_slice(&[0, 0x18, 0]); // decoder buffer: 6144 bytes
            decoder.extend_from_slice(&info.bitrate.to_be_bytes()); // max
            decoder.extend_from_slice(&info.bitrate.to_be_bytes()); // average
            decoder.extend(descriptor(0x05, &asc));
            let mut es = vec![0, 0, 0]; // ES_ID 0, no flags
            es.extend(descriptor(0x04, &decoder));
            es.extend(descriptor(0x06, &[0x02])); // SL config: MP4
            let mut body = vec![0, 0, 0, 0]; // full box version and flags
            body.extend(descriptor(0x03, &es));
            Ok((*b"mp4a", *b"esds", body))
        }
        // Little-endian (flag bit 0), 16 bits per sample.
        AudioCodec::Pcm => Ok((*b"ipcm", *b"pcmC", vec![0, 0, 0, 0, 1, 16])),
    }
}

#[cfg(test)]
mod tests {
    use super::{audio_specific_config, config_from_esds, sample_entry};
    use glint_core::media::{AudioCodec, AudioInfo};

    #[test]
    fn aac_lc_48k_stereo_is_the_well_known_0x1190() {
        assert_eq!(audio_specific_config(48_000, 2).unwrap(), [0x11, 0x90]);
        assert_eq!(audio_specific_config(44_100, 2).unwrap(), [0x12, 0x10]);
        assert!(audio_specific_config(47_000, 2).is_err());
    }

    #[test]
    fn esds_nests_its_descriptors_with_correct_lengths() {
        let info = AudioInfo {
            codec: AudioCodec::Aac,
            rate: 48_000,
            channels: 2,
            bitrate: 160_000,
        };
        let entry = sample_entry(&info).unwrap();
        assert_eq!((&entry.sample_entry, &entry.config_box), (b"mp4a", b"esds"));
        let body = entry.config;
        // version/flags, ES (tag 3, length covers the rest).
        assert_eq!(&body[..4], &[0, 0, 0, 0]);
        assert_eq!(body[4], 0x03);
        assert_eq!(usize::from(body[5]), body.len() - 6);
        let asc_at = body.windows(4).position(|w| w == [0x05, 2, 0x11, 0x90]);
        assert!(asc_at.is_some(), "{body:02x?}");
        // And a decoder gets it back out.
        assert_eq!(config_from_esds(&body), Some(vec![0x11, 0x90]));
        assert_eq!(config_from_esds(&[0, 0, 0, 0, 0x99, 1, 0]), None);
        assert_eq!(config_from_esds(&body[..9]), None);
    }
}
