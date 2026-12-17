//! A replay-buffer snapshot to a fragmented MP4 file: parameter sets
//! lifted into the sample entry, one fragment per GOP, times from the capture clock,
//! and each audio track's cut interleaved a GOP at a time, its edit list placing its
//! first sample exactly on the first video frame.

use std::io::Write;

use glint_core::audio_ring::AudioCut;
use glint_core::clock::Timestamp;
use glint_core::media::{Codec, Packet};
use glint_core::ring::Snapshot;

use crate::MuxError;
use crate::mp4::{Edit, Media, Run, Sample, TrackConfig, Writer};
use crate::nal::{Kind, kind, split_annex_b};
use crate::{aac, av1, avc, hevc};

/// An audio track for a clip.
#[derive(Clone, Copy, Debug)]
pub struct ClipAudio<'a> {
    /// The track's packets for the clip's time range.
    pub cut: &'a AudioCut,
    /// What players list it as.
    pub name: &'a str,
    /// Played by default; give this to one track only (the game).
    pub enabled: bool,
}

/// Handler name of the video track.
const VIDEO_NAME: &str = "Glint";

/// Track timescale: 90 kHz divides every common frame rate's frame time closely.
pub const TIMESCALE: u32 = 90_000;

/// What was written.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Summary {
    /// Samples written.
    pub frames: u32,
    /// Sync samples written.
    pub keyframes: u32,
    /// Track length in [`TIMESCALE`] ticks.
    pub duration_ticks: u64,
    /// File size.
    pub bytes: u64,
}

impl Summary {
    /// Track length in milliseconds.
    pub fn duration_ms(&self) -> u64 {
        self.duration_ticks * 1000 / u64::from(TIMESCALE)
    }
}

/// Muxes `snapshot` and `audio` into `out`. The first video frame is time zero.
pub fn write_clip<W: Write>(
    snapshot: &Snapshot,
    audio: &[ClipAudio<'_>],
    out: W,
) -> Result<(Summary, W), MuxError> {
    write_tracks(snapshot, audio, None, out)
}

/// Muxes a video-only `snapshot` that plays from `start` (on the capture clock) for
/// `duration_ms`: the edit list skips what came before. For the camera file beside a
/// clip, which then starts exactly where the clip does.
pub fn write_aligned<W: Write>(
    snapshot: &Snapshot,
    start: Timestamp,
    duration_ms: u64,
    out: W,
) -> Result<(Summary, W), MuxError> {
    write_tracks(snapshot, &[], Some((start, duration_ms)), out)
}

fn write_tracks<W: Write>(
    snapshot: &Snapshot,
    audio: &[ClipAudio<'_>],
    align: Option<(Timestamp, u64)>,
    out: W,
) -> Result<(Summary, W), MuxError> {
    let packets = &snapshot.packets;
    let first = packets.first().ok_or(MuxError::Empty)?;
    if !first.keyframe {
        return Err(MuxError::NotAKeyframe);
    }
    let info = snapshot.info;
    let (entry, samples) = match info.codec {
        Codec::H264 | Codec::Hevc => nal_track(info.codec, packets)?,
        Codec::Av1 => av1_track(packets)?,
    };
    // Times relative to the first packet, each rounded to the nearest tick once, so
    // durations never drift.
    let origin = first.time;
    let to_ticks = |nanos: u64| -> u64 {
        ((u128::from(nanos) * u128::from(TIMESCALE) + 500_000_000) / 1_000_000_000) as u64
    };
    let ticks = |t: Timestamp| to_ticks(t.saturating_since(origin).as_nanos() as u64);
    let video = TrackConfig {
        id: 1,
        media: Media::Video {
            width: info.width,
            height: info.height,
            color: info.color,
        },
        timescale: TIMESCALE,
        sample_entry: entry.sample_entry,
        config_box: entry.config_box,
        config: entry.config,
        name: VIDEO_NAME.into(),
        // Aligned to a start before the first packet: delay it; after: skip to it.
        edit: match align {
            Some((start, _)) if start < origin => {
                let late = origin.saturating_since(start);
                Edit::Delay(u64::try_from(late.as_millis()).unwrap_or(0))
            }
            Some((start, _)) if start > origin => Edit::Skip(ticks(start)),
            _ => Edit::None,
        },
        enabled: true,
    };
    let frame_ticks = to_ticks(info.frame_duration().as_nanos() as u64);
    let mut times: Vec<u64> = packets.iter().map(|p| ticks(p.time)).collect();
    times.push(times.last().copied().unwrap_or(0) + frame_ticks.max(1));
    let duration_ticks = times.last().copied().unwrap_or(0);
    let mut summary = Summary {
        frames: 0,
        keyframes: 0,
        duration_ticks,
        bytes: 0,
    };

    // Video fragments: one per GOP, with each GOP's start in seconds.
    let mut gops: Vec<(u64, Vec<Sample>)> = Vec::new();
    for (i, (packet, data)) in packets.iter().zip(samples).enumerate() {
        if packet.keyframe || gops.is_empty() {
            gops.push((times[i], Vec::new()));
        }
        let duration = u32::try_from(times[i + 1] - times[i]).unwrap_or(u32::MAX);
        if let Some((_, gop)) = gops.last_mut() {
            gop.push(Sample {
                data,
                duration: duration.max(1),
                sync: packet.keyframe,
            });
        }
        summary.frames += 1;
        summary.keyframes += u32::from(packet.keyframe);
    }

    let (audio_tracks, audio_samples) = audio_tracks(audio)?;
    let mut tracks = vec![video];
    tracks.extend(audio_tracks);
    let presented = align.map_or(summary.duration_ms(), |(_, ms)| ms);
    let mut writer = Writer::new(out, tracks, presented)?;
    write_fragments(&mut writer, &gops, &audio_samples)?;
    let (out, bytes) = writer.finish()?;
    summary.bytes = bytes;
    Ok((summary, out))
}

/// Each audio track's samples, with their decode times (track ticks) and when
/// each starts playing (seconds from the first video frame).
type AudioSamples = Vec<Vec<(u64, f64, Sample)>>;

/// The audio tracks, numbered after the video's.
fn audio_tracks(audio: &[ClipAudio<'_>]) -> Result<(Vec<TrackConfig>, AudioSamples), MuxError> {
    let mut tracks = Vec::new();
    let mut audio_samples: AudioSamples = Vec::new();
    for (n, track) in audio.iter().enumerate() {
        let cut = track.cut;
        let entry = aac::sample_entry(&cut.info)?;
        tracks.push(TrackConfig {
            id: 2 + n as u32,
            media: Media::Audio {
                channels: cut.info.channels,
                rate: cut.info.rate,
            },
            timescale: cut.info.rate,
            sample_entry: entry.sample_entry,
            config_box: entry.config_box,
            config: entry.config,
            name: track.name.to_owned(),
            edit: if cut.skip > 0 {
                Edit::Skip(u64::from(cut.skip))
            } else {
                Edit::None
            },
            enabled: track.enabled,
        });
        // Each packet's decode time (track ticks) and when it starts playing
        // (seconds from the first video frame).
        let rate = f64::from(cut.info.rate.max(1));
        let mut decode = 0u64;
        let mut list = Vec::with_capacity(cut.packets.len());
        for packet in &cut.packets {
            let plays = (decode as f64 - f64::from(cut.skip)) / rate;
            list.push((
                decode,
                plays,
                Sample {
                    data: packet.data.to_vec(),
                    duration: packet.frames.max(1),
                    sync: true,
                },
            ));
            decode += u64::from(packet.frames);
        }
        audio_samples.push(list);
    }
    Ok((tracks, audio_samples))
}

/// One fragment per GOP: the GOP, and the audio that starts playing before the
/// next one (the last takes the rest).
fn write_fragments<W: Write>(
    writer: &mut Writer<W>,
    gops: &[(u64, Vec<Sample>)],
    audio_samples: &AudioSamples,
) -> Result<(), MuxError> {
    let mut next_audio = vec![0usize; audio_samples.len()];
    let gop_count = gops.len();
    for (g, (start, gop)) in gops.iter().enumerate() {
        // Audio that starts playing before the next GOP rides in this fragment.
        let until = gops
            .get(g + 1)
            .map(|(next, _)| *next as f64 / f64::from(TIMESCALE));
        let mut chunks: Vec<(u32, u64, Vec<Sample>)> = Vec::new();
        for (n, list) in audio_samples.iter().enumerate() {
            let from = next_audio[n];
            let mut to = from;
            while to < list.len() && (g + 1 == gop_count || until.is_some_and(|u| list[to].1 < u)) {
                to += 1;
            }
            next_audio[n] = to;
            if to > from {
                let decode_time = list[from].0;
                let samples = list[from..to].iter().map(|(_, _, s)| s.clone()).collect();
                chunks.push((2 + n as u32, decode_time, samples));
            }
        }
        let mut runs = vec![Run {
            track: 1,
            decode_time: *start,
            samples: gop,
        }];
        runs.extend(chunks.iter().map(|(track, decode_time, samples)| Run {
            track: *track,
            decode_time: *decode_time,
            samples,
        }));
        writer.fragment(&runs)?;
    }
    Ok(())
}

/// A video sample entry: its name, configuration box and body.
struct Entry {
    sample_entry: [u8; 4],
    config_box: [u8; 4],
    config: Vec<u8>,
}

/// H.264 or HEVC: parameter sets from the first keyframe go into the sample entry.
/// If every keyframe repeats the same ones they are stripped from samples (`avc1`,
/// `hvc1`, the most compatible entries); if any differ they stay in-band (`avc3`,
/// `hev1`), so a mid-clip change still decodes.
fn nal_track(codec: Codec, packets: &[Packet]) -> Result<(Entry, Vec<Vec<u8>>), MuxError> {
    let mut vps: Vec<&[u8]> = Vec::new();
    let mut sps: Vec<&[u8]> = Vec::new();
    let mut pps: Vec<&[u8]> = Vec::new();
    let mut in_band_differs = false;
    let units: Vec<Vec<&[u8]>> = packets.iter().map(|p| split_annex_b(&p.data)).collect();
    for nals in &units {
        for nal in nals {
            let list = match kind(codec, nal) {
                Kind::Vps => &mut vps,
                Kind::Sps => &mut sps,
                Kind::Pps => &mut pps,
                Kind::Framing | Kind::KeySlice | Kind::Other => continue,
            };
            if list.is_empty() {
                list.push(nal);
            } else if !list.contains(nal) {
                in_band_differs = true;
            }
        }
    }
    let first_sps = *sps
        .first()
        .ok_or(MuxError::Codec("no SPS in the first keyframe"))?;
    if pps.is_empty() {
        return Err(MuxError::Codec("no PPS in the first keyframe"));
    }
    let (sample_entry, config_box, config) = match codec {
        Codec::H264 => (
            if in_band_differs { *b"avc3" } else { *b"avc1" },
            *b"avcC",
            avc::config_record(first_sps, &pps)?,
        ),
        Codec::Hevc | Codec::Av1 => (
            if in_band_differs { *b"hev1" } else { *b"hvc1" },
            *b"hvcC",
            hevc::config_record(
                vps.first()
                    .ok_or(MuxError::Codec("no VPS in the first keyframe"))?,
                first_sps,
                &pps,
            )?,
        ),
    };
    let samples = units
        .iter()
        .map(|nals| {
            let mut out = Vec::new();
            for nal in nals {
                let keep = match kind(codec, nal) {
                    Kind::Vps | Kind::Sps | Kind::Pps => in_band_differs,
                    Kind::Framing => false,
                    Kind::KeySlice | Kind::Other => true,
                };
                if keep {
                    out.extend_from_slice(&(nal.len() as u32).to_be_bytes());
                    out.extend_from_slice(nal);
                }
            }
            out
        })
        .collect();
    Ok((
        Entry {
            sample_entry,
            config_box,
            config,
        },
        samples,
    ))
}

fn av1_track(packets: &[Packet]) -> Result<(Entry, Vec<Vec<u8>>), MuxError> {
    let obus = av1::split(&packets[0].data)?;
    let header = obus
        .iter()
        .find(|o| o.kind == av1::obu_type::SEQUENCE_HEADER)
        .ok_or(MuxError::Codec("no sequence header in the first keyframe"))?;
    let config = av1::config_record(header)?;
    let samples = packets
        .iter()
        .map(|p| av1::to_sample(&p.data))
        .collect::<Result<_, _>>()?;
    Ok((
        Entry {
            sample_entry: *b"av01",
            config_box: *b"av1C",
            config,
        },
        samples,
    ))
}
