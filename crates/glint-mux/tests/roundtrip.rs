//! Write clips from synthetic packets and read them back: structure, times, sync
//! flags and parameter-set handling for each codec.

use std::sync::Arc;
use std::time::Duration;

use glint_core::audio_ring::AudioRing;
use glint_core::clock::Timestamp;
use glint_core::media::{AudioCodec, AudioInfo, Codec, Packet, StreamInfo};
use glint_core::ring::{Limits, RingBuffer};
use glint_mux::bits::BitWriter;
use glint_mux::nal::{from_rbsp, join_annex_b, split_annex_b};
use glint_mux::{ClipAudio, TIMESCALE, mp4, write_clip};

const H264_SPS: &[u8] = &[0x67, 66, 0xc0, 40, 0xf4];
const H264_PPS: &[u8] = &[0x68, 0xce, 0x38, 0x80];

fn hevc_sps() -> Vec<u8> {
    let mut w = BitWriter::new();
    w.bits(0x4201, 16);
    w.bits(0, 4);
    w.bits(0, 3);
    w.bit(true);
    w.bits(0x01, 8);
    w.bits(0x6000_0000, 32);
    w.bits(0x9000_0000_0000, 48);
    w.bits(120, 8);
    w.ue(0);
    w.ue(1);
    w.ue(1280);
    w.ue(720);
    w.bit(false);
    w.ue(0);
    w.ue(0);
    w.trailing_bits();
    from_rbsp(&w.finish())
}

/// 10 fps, keyframe every 10 frames. Keyframes repeat the parameter sets, as the
/// encoders are configured to.
fn packets(codec: Codec, frames: u64) -> Vec<Packet> {
    let sps = hevc_sps();
    (0..frames)
        .map(|i| {
            let key = i % 10 == 0;
            let payload = [0x11, i as u8, 0, 0, 0, 0x22];
            let data = match codec {
                Codec::H264 => {
                    let slice: &[u8] = &[if key { 0x65 } else { 0x41 }, 0x88, i as u8];
                    let mut units = vec![&[0x09u8, 0xf0][..]];
                    if key {
                        units.extend([H264_SPS, H264_PPS]);
                    }
                    units.push(slice);
                    units.push(&payload);
                    join_annex_b(units)
                }
                Codec::Hevc => {
                    let slice: &[u8] = &[if key { 0x26 } else { 0x02 }, 0x01, i as u8];
                    let vps: &[u8] = &[0x40, 0x01, 0x0c];
                    let pps: &[u8] = &[0x44, 0x01, 0xc1];
                    let mut units = Vec::new();
                    if key {
                        units.extend([vps, sps.as_slice(), pps]);
                    }
                    units.push(slice);
                    join_annex_b(units)
                }
                Codec::Av1 => unreachable!("AV1 is covered by unit tests in av1.rs"),
            };
            Packet {
                time: Timestamp::from_nanos(1_000_000_000 + i * 100_000_000),
                keyframe: key,
                data: Arc::from(data),
            }
        })
        .collect()
}

fn snapshot(codec: Codec, frames: u64, seconds: u64) -> glint_core::ring::Snapshot {
    let mut ring = RingBuffer::new(Limits {
        max_age: Duration::from_secs(60),
        max_bytes: usize::MAX,
    });
    ring.begin(StreamInfo {
        codec,
        width: 1280,
        height: 720,
        fps: 10,
        color: glint_core::media::Color::default(),
    });
    for p in packets(codec, frames) {
        assert!(ring.push(p));
    }
    ring.snapshot(Duration::from_secs(seconds))
        .expect("the ring holds packets")
}

#[test]
fn h264_clip_reads_back_exactly() {
    let snap = snapshot(Codec::H264, 55, 3);
    assert_eq!(
        snap.packets.len(),
        35,
        "3 s back from 5.5 s is 2.5 s; the keyframe at or before it is 2 s"
    );
    let (summary, bytes) = write_clip(&snap, &[], Vec::new()).unwrap();
    assert_eq!(summary.bytes as usize, bytes.len());
    assert_eq!((summary.frames, summary.keyframes), (35, 4));
    assert_eq!(summary.duration_ms(), 3500);

    let file = mp4::read(&bytes).unwrap();
    assert_eq!(&file.track.sample_entry, b"avc1");
    assert_eq!((file.track.width, file.track.height), (1280, 720));
    assert_eq!(file.track.timescale, TIMESCALE);
    assert_eq!(file.track.color, Some((1, 1, 1, false)));
    assert_eq!(file.duration_ms, 3500);
    assert_eq!(file.fragments, 4);
    assert_eq!(file.random_access.len(), 4);
    assert_eq!(file.samples.len(), 35);
    assert!(file.samples[0].sync);
    assert_eq!(file.samples.iter().filter(|s| s.sync).count(), 4);
    for (i, s) in file.samples.iter().enumerate() {
        assert_eq!(s.time, i as u64 * 9000, "100 ms per frame at 90 kHz");
        assert_eq!(s.duration, 9000);
    }
    // The first sample is the IDR slice and its payload, length-prefixed, without
    // the access unit delimiter or the parameter sets (they live in avcC).
    let data = file.sample_data(&bytes, &file.samples[0]);
    assert_eq!(&data[..4], &3u32.to_be_bytes());
    assert_eq!(data[4], 0x65);
    assert_eq!(data.len(), 4 + 3 + 4 + 6);
    assert!(
        file.track
            .config
            .windows(H264_SPS.len())
            .any(|w| w == H264_SPS)
    );
    // Random access points at the moof of each keyframe.
    for (time, offset) in &file.random_access {
        let moof = &bytes[*offset as usize + 4..*offset as usize + 8];
        assert_eq!(moof, b"moof");
        assert!(file.samples.iter().any(|s| s.sync && s.time == *time));
    }
}

/// the file declares the stream's own color in `colr`.
#[test]
fn the_clip_declares_the_stream_s_color() {
    use glint_core::media::{Color, ColorRange, ColorSpace};
    let mut snap = snapshot(Codec::Hevc, 20, 2);
    for (color, codes) in [
        (Color::default(), (1, 1, 1, false)),
        (
            Color {
                space: ColorSpace::Srgb,
                range: ColorRange::Full,
            },
            (1, 13, 1, true),
        ),
    ] {
        snap.info.color = color;
        let (_, bytes) = write_clip(&snap, &[], Vec::new()).unwrap();
        let file = mp4::read(&bytes).unwrap();
        assert_eq!(file.track.color, Some(codes));
        assert_eq!(Color::from_codes(file.track.color), color);
    }
}

#[test]
fn hevc_clip_keeps_annex_b_contents_in_order() {
    let snap = snapshot(Codec::Hevc, 30, 10);
    let (_, bytes) = write_clip(&snap, &[], Vec::new()).unwrap();
    let file = mp4::read(&bytes).unwrap();
    assert_eq!(&file.track.sample_entry, b"hvc1");
    assert_eq!(file.track.config[0], 1);
    assert_eq!(file.samples.len(), 30);
    // Converting samples back to Annex B gives each packet's slice.
    for (sample, packet) in file.samples.iter().zip(&snap.packets) {
        let data = file.sample_data(&bytes, sample);
        let len = u32::from_be_bytes([data[0], data[1], data[2], data[3]]) as usize;
        let slice = &data[4..4 + len];
        let original = split_annex_b(&packet.data);
        assert_eq!(slice, *original.last().unwrap());
        assert_eq!(sample.sync, packet.keyframe);
    }
}

#[test]
fn changing_parameter_sets_stay_in_band() {
    let mut snap = snapshot(Codec::H264, 20, 10);
    // The second keyframe carries a different SPS (level 41).
    let second = snap
        .packets
        .iter_mut()
        .find(|p| p.keyframe && p.time > Timestamp::from_nanos(1_000_000_000))
        .unwrap();
    let other_sps: &[u8] = &[0x67, 66, 0xc0, 41, 0xf4];
    second.data = Arc::from(join_annex_b([other_sps, H264_PPS, &[0x65, 0x88, 0x01][..]]));
    let (_, bytes) = write_clip(&snap, &[], Vec::new()).unwrap();
    let file = mp4::read(&bytes).unwrap();
    assert_eq!(&file.track.sample_entry, b"avc3");
    let sample = file.samples.iter().filter(|s| s.sync).nth(1).unwrap();
    let data = file.sample_data(&bytes, sample);
    assert_eq!(data[4], 0x67, "the SPS is still in the sample");
}

#[test]
fn refuses_what_cannot_decode() {
    let mut snap = snapshot(Codec::H264, 20, 10);
    snap.packets.remove(0);
    assert!(matches!(
        write_clip(&snap, &[], Vec::new()),
        Err(glint_mux::MuxError::NotAKeyframe)
    ));
}

#[test]
fn a_file_cut_after_any_fragment_still_parses() {
    let snap = snapshot(Codec::H264, 40, 10);
    let (_, bytes) = write_clip(&snap, &[], Vec::new()).unwrap();
    let file = mp4::read(&bytes).unwrap();
    let second_moof = file.random_access[1].1 as usize;
    let cut = mp4::read(&bytes[..second_moof]).unwrap();
    assert_eq!(cut.samples.len(), 10);
    assert!(cut.samples[0].sync);
}

const CLICK: i16 = 20_000;

/// A PCM ring whose stream starts at `origin` seconds and runs to 7 s, with a click
/// (one frame at full `CLICK`) at every half second of the service clock.
fn pcm_ring(origin: f64) -> AudioRing {
    let info = AudioInfo {
        codec: AudioCodec::Pcm,
        rate: 48_000,
        channels: 2,
        bitrate: 0,
    };
    let mut ring = AudioRing::new(Duration::from_secs(60));
    ring.begin(info, Arc::from(vec![0u8; 4096]));
    let start = (origin * 48_000.0) as u64;
    let packets = (7.0 - origin) as u64 * 48_000 / 1024;
    for k in 0..packets {
        let mut data = Vec::with_capacity(4096);
        for n in 0..1024u64 {
            let frame = start + k * 1024 + n;
            let v = if frame.is_multiple_of(24_000) {
                CLICK
            } else {
                0
            };
            for _ in 0..2 {
                data.extend_from_slice(&v.to_le_bytes());
            }
        }
        let time = Timestamp::from_nanos((start + k * 1024) * 1_000_000_000 / 48_000);
        let packet = Packet {
            time,
            keyframe: true,
            data: Arc::from(data),
        };
        assert!(ring.push(packet, Arc::from(vec![0u16; 4])));
    }
    ring
}

/// Clip-time positions (frames from the first video frame) of the clicks in a
/// read-back PCM track.
fn clicks(bytes: &[u8], file: &mp4::File, track: &mp4::AudioTrack) -> Vec<u64> {
    let mut pcm = Vec::new();
    for s in &track.samples {
        pcm.extend_from_slice(file.sample_data(bytes, s));
    }
    pcm.as_chunks::<4>()
        .0
        .iter()
        .enumerate()
        .filter(|(_, f)| i16::from_le_bytes([f[0], f[1]]) == CLICK)
        .filter_map(|(i, _)| (i as u64).checked_sub(track.skip))
        .collect()
}

/// audio tracks land sample-exactly on the video timeline, a late track is
/// led by silence, and only the first track plays by default.
#[test]
fn audio_tracks_line_up_with_video_to_the_sample() {
    let snap = snapshot(Codec::H264, 55, 3);
    let first_video = snap.packets[0].time;
    assert_eq!(first_video, Timestamp::from_nanos(3_000_000_000));
    let end = Timestamp::from_nanos(6_500_000_000);
    let game = pcm_ring(0.5).cut(first_video, end).unwrap();
    let mic = pcm_ring(4.25).cut(first_video, end).unwrap();
    let audio = [
        ClipAudio {
            cut: &game,
            name: "Game",
            enabled: true,
        },
        ClipAudio {
            cut: &mic,
            name: "Mic",
            enabled: false,
        },
    ];
    let (summary, bytes) = write_clip(&snap, &audio, Vec::new()).unwrap();
    assert_eq!(summary.duration_ms(), 3500);
    let file = mp4::read(&bytes).unwrap();
    assert_eq!(file.samples.len(), 35, "video is untouched");
    assert_eq!(file.audio.len(), 2);
    let (g, m) = (&file.audio[0], &file.audio[1]);
    assert_eq!((g.name.as_str(), g.enabled), ("Game", true));
    assert_eq!((m.name.as_str(), m.enabled), ("Mic", false));
    assert_eq!(&g.sample_entry, b"ipcm");
    assert_eq!((g.timescale, g.rate, g.channels), (48_000, 48_000, 2));
    assert_eq!(g.skip, u64::from(game.skip));
    assert!(g.duration_seconds() >= 3.5, "{}", g.duration_seconds());

    // Clicks every half second from 3.0 s (the first video frame) land at exactly
    // clip time (click - 3.0 s): sample-exact.
    let expected: Vec<u64> = (0..6).map(|i| i * 24_000).collect();
    assert_eq!(clicks(&bytes, &file, g)[..6], expected[..]);
    // The mic joined at 4.25 s: its first click (4.5 s) is at clip time 1.5 s.
    assert_eq!(clicks(&bytes, &file, m)[0], 72_000);

    // Indexing from a seekable file reads the same, without the media data, and
    // keeps the tracks in file order (the player relies on it).
    let indexed = mp4::index(std::io::Cursor::new(&bytes)).unwrap();
    assert_eq!(indexed, file);
    // A file still being written (cut inside its last fragment) indexes what came
    // before.
    let cut = mp4::index(std::io::Cursor::new(&bytes[..bytes.len() - 7])).unwrap();
    assert_eq!(cut.audio.len(), 2);

    // Audio is interleaved with video: every fragment carries both tracks.
    assert_eq!(file.fragments, 4);
    assert!(g.samples.windows(2).all(|w| w[0].offset < w[1].offset));
}
