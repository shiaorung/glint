//! ISO base media file format (MP4), fragmented: one video track and any number of
//! audio tracks.

mod read;
mod write;

pub use read::{AudioTrack, File, Mp4Error, SampleInfo, TrackInfo, index, read};
pub use write::Writer;

/// What a track carries.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Media {
    /// Pictures of this size.
    Video {
        /// Width in pixels.
        width: u32,
        /// Height in pixels.
        height: u32,
        /// How their color is coded, declared in `colr`.
        color: glint_core::media::Color,
    },
    /// Sound.
    Audio {
        /// Channels.
        channels: u16,
        /// Frames per second.
        rate: u32,
    },
}

/// One track to write.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TrackConfig {
    /// Track id, from 1.
    pub id: u32,
    /// Video or audio, with its shape.
    pub media: Media,
    /// Ticks per second for sample times.
    pub timescale: u32,
    /// Sample entry name: `avc1`, `avc3`, `hvc1`, `hev1`, `av01`, `mp4a` or `ipcm`.
    pub sample_entry: [u8; 4],
    /// Configuration box name: `avcC`, `hvcC`, `av1C`, `esds` or `pcmC`.
    pub config_box: [u8; 4],
    /// Configuration box body, written as is (full boxes include version and flags).
    pub config: Vec<u8>,
    /// Handler name: what players list the track as.
    pub name: String,
    /// Where the track starts relative to the presentation (the edit list).
    pub edit: Edit,
    /// Played by default. Of the audio tracks, only one should be.
    pub enabled: bool,
}

/// How a track lines up with the presentation's time zero.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Edit {
    /// Its first sample plays at zero. No edit list.
    #[default]
    None,
    /// Its media from this time (track ticks) plays at zero: earlier media, like an
    /// AAC priming packet, is skipped.
    Skip(u64),
    /// Its first sample plays this many ms after zero (an empty edit first).
    Delay(u64),
}

/// One sample ready to write: length-prefixed NAL units, AV1 OBUs, or an audio
/// packet.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Sample {
    /// The bytes as they go into `mdat`.
    pub data: Vec<u8>,
    /// Duration in track ticks.
    pub duration: u32,
    /// A sync sample (keyframe; every audio packet).
    pub sync: bool,
}

/// One track's samples in a fragment.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Run<'a> {
    /// Track id.
    pub track: u32,
    /// Decode time of the first sample, track ticks.
    pub decode_time: u64,
    /// The samples.
    pub samples: &'a [Sample],
}

/// Appends a box: size, name, then whatever `body` writes. Writes in place, so
/// positions taken inside `body` are positions in `out`.
pub(crate) fn boxed(out: &mut Vec<u8>, name: [u8; 4], body: impl FnOnce(&mut Vec<u8>)) {
    let start = out.len();
    out.extend_from_slice(&[0; 4]);
    out.extend_from_slice(&name);
    body(out);
    let size = (out.len() - start) as u32;
    out[start..start + 4].copy_from_slice(&size.to_be_bytes());
}

/// Appends a full box: a box whose body starts with a version byte and 24 flag bits.
pub(crate) fn full_box(
    out: &mut Vec<u8>,
    name: [u8; 4],
    version: u8,
    flags: u32,
    body: impl FnOnce(&mut Vec<u8>),
) {
    boxed(out, name, |b| {
        b.push(version);
        b.extend_from_slice(&flags.to_be_bytes()[1..]);
        body(b);
    });
}
